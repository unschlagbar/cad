//! Where input goes, in one order:
//! 1. Window events that are no input (size, focus, a dropped file) are
//!    handled first.
//! 2. A running modal gets every input event, and the UI none (`modal_event`).
//! 3. Cursor moves are coalesced and given to the UI once per batch.
//! 4. Everything else goes to the UI. A key it did not use goes to sketch
//!    mode's typed value, then to the shortcuts (`shortcut`), and pointer
//!    input on the viewport canvas to the viewport (`viewport_input`).
//!
//! Real input and the budget run both come in through `window_input` and
//! `mouse_motion` (raw motion, read only during a pointer grab).

use iron_oxide::ui::shortcut_key;
use winit::{
    event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::ActiveEventLoop,
    keyboard::ModifiersState,
};

use super::{
    App,
    modal::PointerGrab,
    project::Proceed,
    redraw::RedrawFlags,
    selecting::Click,
    shortcuts::{self, Chord, Context},
    transform::Tool,
    view::PIXELS_PER_NOTCH,
};
use crate::{
    render::{NavHit, Renderer, VIEWPORT_CANVAS},
    ui,
};

/// Whether `event` is input, which a modal or the budget run takes over.
pub(super) fn is_input(event: &WindowEvent) -> bool {
    matches!(
        event,
        WindowEvent::CursorMoved { .. }
            | WindowEvent::CursorEntered { .. }
            | WindowEvent::CursorLeft { .. }
            | WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::KeyboardInput { .. }
            | WindowEvent::Ime(_)
            | WindowEvent::Touch(_)
    )
}

impl App {
    /// A window event, real or from the budget run.
    pub(super) fn window_input(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        if self.window_changed(event_loop, &event) {
            return;
        }
        if self.modal.is_some() && is_input(&event) {
            return self.modal_event(event_loop, &event);
        }
        if let WindowEvent::CursorMoved { position, .. } = event {
            self.cursor = position;
            self.pending_move = true;
            return;
        }
        // Everything else sees the UI hover at the latest cursor position.
        self.flush_move();
        let Some(window) = &self.window else {
            return;
        };
        let used = self.ui.window_event(&event, window).is_new();
        match &event {
            WindowEvent::KeyboardInput { event: key, .. } => {
                if !used && !self.type_into_sketch(key) {
                    self.shortcut(event_loop, key);
                }
            }
            _ => self.viewport_input(event_loop, &event, used),
        }
    }

    /// Window events that are no input; returns whether `event` was one
    /// that ends here.
    fn window_changed(&mut self, event_loop: &ActiveEventLoop, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::Resized(size) => {
                self.size = *size;
                if let Some(window) = &self.window {
                    ui::show_maximized(&mut self.ui, window.is_maximized());
                }
                self.redraw.mark(RedrawFlags::SURFACE);
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.ui.set_scale_factor(*scale_factor as f32);
                // The overlay is drawn at the new scale too; the size follows in `Resized`.
                self.redraw.mark(RedrawFlags::UI | RedrawFlags::OVERLAY);
            }
            WindowEvent::CloseRequested => self.ask_unsaved(event_loop, Proceed::Exit),
            WindowEvent::DroppedFile(path) => self.dropped(event_loop, path.clone()),
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
                // Ctrl snaps at once, without waiting for motion.
                self.update_tool();
                return false;
            }
            WindowEvent::Focused(false) => {
                self.end_modal(event_loop, true);
                self.cancel_sketch_drag();
                self.ui.cancel_capture();
                return false;
            }
            _ => return false,
        }
        true
    }

    /// Pointer input the UI passed on; what lands on the viewport canvas
    /// belongs to the viewport. `used` says whether the UI used it.
    fn viewport_input(&mut self, event_loop: &ActiveEventLoop, event: &WindowEvent, used: bool) {
        let on_viewport = self.ui.hovered_canvas() == Some(VIEWPORT_CANVAS);
        match *event {
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                self.sketch_release();
            }
            _ if !on_viewport => {}
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } => match button {
                MouseButton::Left => self.viewport_press(event_loop),
                MouseButton::Middle => self.start_camera_drag(event_loop),
                MouseButton::Right if self.sketching.as_ref().is_some_and(|mode| mode.dragging()) => {
                    self.cancel_sketch_drag()
                }
                MouseButton::Right => {
                    let panel = ui::panel_shown(&mut self.ui);
                    let entries =
                        ui::context_menu(&self.doc, &self.selection, &self.view.camera, panel);
                    self.open_menu(entries);
                }
                _ => {}
            },
            WindowEvent::MouseWheel { delta, .. } if !used => self.wheel_zoom(match delta {
                MouseScrollDelta::LineDelta(_, y) => y as f64,
                MouseScrollDelta::PixelDelta(position) => position.y / PIXELS_PER_NOTCH,
            }),
            _ => {}
        }
    }

    /// A left press on the viewport: the view widget's, sketch mode's, a
    /// gizmo handle's drag, or a click that selects.
    fn viewport_press(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(hit) = self.navigator_at(self.cursor) {
            let click = match hit {
                NavHit::Ball(preset) => Some(preset),
                NavHit::Disc => None,
            };
            return self.start_navigator_drag(event_loop, click);
        }
        match self.renderer.as_ref().and_then(Renderer::gizmo_hovered) {
            _ if self.sketching.is_some() => self.sketch_press(self.modifiers.shift_key()),
            Some(handle) => self.start_transform(event_loop, Tool::Move, Some(handle)),
            None => self.click(Click {
                toggle: self.modifiers.shift_key(),
                chain: self.modifiers.alt_key(),
            }),
        }
    }

    /// Gives the UI the coalesced cursor move, if one waits.
    pub(super) fn flush_move(&mut self) {
        if std::mem::take(&mut self.pending_move) {
            self.pointer_moved();
        }
    }

    /// Hover tests at `cursor`: the UI's, then the viewport's for what the
    /// UI leaves to it.
    pub(super) fn pointer_moved(&mut self) {
        self.ui.pointer_moved(self.cursor);
        let over_viewport = self.ui.hovered_canvas() == Some(VIEWPORT_CANVAS);
        self.hover_viewport(over_viewport.then_some(self.cursor));
    }

    /// Starts or ends the pointer grab a UI drag asks for.
    pub(super) fn sync_ui_grab(&mut self, event_loop: &ActiveEventLoop) {
        let Some(window) = &self.window else {
            return;
        };
        match (&self.ui_grab, self.ui.pointer_lock_requested()) {
            (None, true) => {
                self.ui_grab = Some(PointerGrab::start(window, event_loop, self.cursor));
                self.ui.set_pointer_locked(true);
            }
            (Some(grab), false) => {
                grab.end(window, event_loop);
                self.cursor = grab.origin;
                self.ui_grab = None;
                self.pointer_moved();
            }
            _ => {}
        }
    }

    /// Runs the action bound to `key`, if any. A bound chord is swallowed
    /// whole, its releases and repeats included; returns whether it was.
    pub(super) fn shortcut(&mut self, event_loop: &ActiveEventLoop, key: &KeyEvent) -> bool {
        let Some(code) = shortcut_key(key) else {
            return false;
        };
        let mut chord = Chord {
            key: code,
            modifiers: self.modifiers,
        };
        let contexts = match &self.modal {
            Some(modal) => modal.contexts(),
            None if self.sketching.is_some() => &[Context::Sketch, Context::Global],
            None => &[Context::Scene, Context::Global],
        };
        // A tool reads Ctrl and Shift as held keys, snap and fine steps;
        // only a transform's axis key takes Shift, for a plane.
        if let [context @ (Context::Transform | Context::Extrude | Context::Pull | Context::Revolve)] = contexts {
            chord.modifiers.remove(ModifiersState::CONTROL);
            if *context != Context::Transform || !shortcuts::AXIS_KEYS.contains(&code) {
                chord.modifiers.remove(ModifiersState::SHIFT);
            }
        }
        let Some(action) = self.shortcuts.lookup(contexts, chord) else {
            return false;
        };
        if key.state == ElementState::Pressed && !key.repeat {
            self.run(event_loop, action);
        }
        true
    }
}

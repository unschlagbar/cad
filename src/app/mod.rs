//! The event loop. Events only mark what is dirty; `about_to_wait` requests a
//! frame when something is, and `RedrawRequested` applies the flags and draws.
//! Otherwise the loop sleeps until the next event or UI deadline.
//!
//! Input routing: a running modal gets every input event. Otherwise keys go to
//! the UI, and those it does not use to the shortcuts; pointer input goes to
//! the UI, and what lands on the viewport canvas belongs to the viewport.

mod alloc_count;
mod frame_stats;
mod modal;
mod redraw;
pub(crate) mod shortcuts;
mod status;

use std::time::Instant;

use iron_oxide::{
    primitives::Vec2,
    ui::{ArteryFont, Ui, UiEvent, ValueChange, shortcut_key},
};
use pyronyx::vk;
use winit::{
    application::ApplicationHandler,
    dpi::{PhysicalPosition, PhysicalSize},
    event::{DeviceEvent, DeviceId, ElementState, KeyEvent, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, DeviceEvents},
    keyboard::ModifiersState,
    window::{Fullscreen, Theme, Window, WindowId},
};

use crate::{
    doc::{Command, Document},
    render::{Display, Lost, OrbitCamera, Renderer, Unit, VIEWPORT_CANVAS, ViewPreset},
    ui,
};
use frame_stats::{FrameSample, FrameStats};
use modal::{Modal, PointerGrab};
use redraw::{Redraw, RedrawFlags};
use shortcuts::{Action, Chord, Context, Shortcuts};
use status::{Editing, StatusLine};

/// Built by `font/atlas.sh`.
pub(crate) const FONT: &[u8] = include_bytes!("../../font/harness.arfont");
pub(crate) const FONT_NAME: &str = "Inter Medium";
/// Merged into the text font, so text can hold icons (`ui::icons`).
pub(crate) const ICON_FONT: &str = "Icons";

pub struct App {
    doc: Document,
    display: Display,
    font: ArteryFont<'static>,
    ui: Ui,
    window: Option<Window>,
    renderer: Option<Renderer>,
    /// The latest size from `Resized`, applied on the next frame.
    size: PhysicalSize<u32>,
    redraw: Redraw,
    stats: FrameStats,
    camera: OrbitCamera,
    cursor: PhysicalPosition<f64>,
    /// `cursor` moved since the UI last saw it. Moves are coalesced: the UI
    /// hit-tests once per batch of events, not once per `CursorMoved`.
    pending_move: bool,
    modifiers: ModifiersState,
    shortcuts: Shortcuts,
    modal: Option<Modal>,
    /// Held while a UI drag asks for a pointer lock.
    ui_grab: Option<PointerGrab>,
    /// The value a field is changing, between its `Begin` and its end.
    editing: Option<Editing>,
    status: StatusLine,
}

impl App {
    pub fn new() -> Self {
        let font = ArteryFont::parse(FONT).expect("font/harness.arfont");
        let mut ui = Ui::create(
            true,
            font.combined(&[FONT_NAME, ICON_FONT])
                .unwrap_or_else(|| panic!("no {FONT_NAME:?} or {ICON_FONT:?} in the atlas")),
            ui::theme(),
        );
        let doc = Document::default();
        let display = Display::default();
        ui::build(&mut ui, &doc, &display);

        Self {
            doc,
            display,
            font,
            ui,
            window: None,
            renderer: None,
            size: PhysicalSize::default(),
            redraw: Redraw::default(),
            stats: FrameStats::default(),
            camera: OrbitCamera::default(),
            cursor: PhysicalPosition::default(),
            pending_move: false,
            modifiers: ModifiersState::empty(),
            shortcuts: Shortcuts::default(),
            modal: None,
            ui_grab: None,
            editing: None,
            status: StatusLine::default(),
        }
    }

    fn draw(&mut self) {
        let Some(renderer) = &mut self.renderer else {
            return;
        };

        let flags = self.redraw.take(&self.ui);
        let allocations = alloc_count::allocations();
        let start = Instant::now();

        if flags.contains(RedrawFlags::SURFACE) {
            let extent = vk::Extent2D {
                width: self.size.width,
                height: self.size.height,
            };
            if renderer.resize(extent).is_err() {
                return self.renderer_lost(flags);
            }
            self.ui.resize(self.size.into());
        }

        let timing = match renderer.draw_frame(&mut self.ui, &self.camera, &self.doc, &self.display)
        {
            Ok(Some(timing)) => timing,
            Ok(None) => {
                // Nothing presented; try again once the surface allows it.
                self.redraw.mark(flags);
                return;
            }
            Err(Lost) => return self.renderer_lost(flags),
        };
        let frame = start.elapsed();
        let allocations = alloc_count::allocations()
            .zip(allocations)
            .map(|(after, before)| after - before);
        let wait_shown = match renderer.wait_shown() {
            Ok(wait) => wait,
            Err(Lost) => return self.renderer_lost(flags),
        };

        self.stats.record(
            flags,
            FrameSample {
                ui_update: timing.ui_update,
                frame,
                wait_shown,
                allocations,
            },
        );
        println!("{}", self.stats.summary());
    }

    /// The GPU device or the surface is gone. The renderer starts over on the
    /// same window, and the frame that failed is drawn again with everything
    /// it needs: the UI's draw data lived in the old renderer.
    fn renderer_lost(&mut self, flags: RedrawFlags) {
        let start = Instant::now();
        if let Some(mut renderer) = self.renderer.take() {
            renderer.destroy();
        }
        if let Some(window) = &self.window {
            self.renderer = Some(Renderer::create(window, &self.font.images[0]));
        }
        println!(
            "cad: GPU device or surface lost; renderer recreated in {:.1} ms",
            start.elapsed().as_secs_f64() * 1000.0
        );
        self.ui.color_changed();
        self.redraw.mark(flags | RedrawFlags::SURFACE);
    }

    fn flush_move(&mut self) {
        if std::mem::take(&mut self.pending_move) {
            self.pointer_moved();
        }
    }

    /// Hover tests at `cursor`: the UI's, then the viewport's for what the
    /// UI leaves to it.
    fn pointer_moved(&mut self) {
        self.ui.pointer_moved(self.cursor);
        let over_viewport = self.ui.hovered_canvas() == Some(VIEWPORT_CANVAS);
        self.hover_viewport(over_viewport.then_some(self.cursor));
    }

    fn hover_viewport(&mut self, cursor: Option<PhysicalPosition<f64>>) {
        let cursor = cursor.filter(|_| self.display.gizmo);
        if let Some(renderer) = &mut self.renderer
            && renderer.hover_gizmo(cursor)
        {
            self.redraw.mark(RedrawFlags::OVERLAY);
        }
    }

    /// Widget events from the UI's queue, drained completely.
    fn handle_ui_events(&mut self, event_loop: &ActiveEventLoop) {
        while let Some(event) = self.ui.pop_event() {
            let mut display = self.display;
            match (event.message, event.event) {
                (ui::CUBE_EDGE, UiEvent::Value(change)) => {
                    self.value_changed("Cube edge", change, Command::SetCubeEdge);
                }
                (ui::RESET_VIEW, UiEvent::Release(MouseButton::Left)) => {
                    self.run(event_loop, Action::ResetView);
                }
                (ui::DIMENSIONS, UiEvent::Toggle(on)) => display.dimensions = on,
                (ui::GIZMO, UiEvent::Toggle(on)) => display.gizmo = on,
                (ui::UNITS, UiEvent::Choice(i)) => display.unit = Unit::ALL[i],
                (ui::DECIMALS, UiEvent::Choice(i)) => display.decimals = i,
                (ui::CONTEXT_MENU, UiEvent::Menu(id)) => {
                    self.menu_chosen(event_loop, id, &mut display);
                }
                _ => {}
            }
            self.set_display(display);
        }
    }

    fn menu_chosen(&mut self, event_loop: &ActiveEventLoop, id: u16, display: &mut Display) {
        let action = match id {
            ui::menu::RESET_VIEW => Action::ResetView,
            ui::menu::VIEW_TOP => Action::View(ViewPreset::Top),
            ui::menu::VIEW_FRONT => Action::View(ViewPreset::Front),
            ui::menu::VIEW_RIGHT => Action::View(ViewPreset::Right),
            ui::menu::VIEW_ISO => Action::View(ViewPreset::Iso),
            ui::menu::UNDO => Action::Undo,
            ui::menu::REDO => Action::Redo,
            ui::menu::PANEL => Action::TogglePanel,
            ui::menu::DIMENSIONS => {
                display.dimensions = !display.dimensions;
                return;
            }
            id => {
                if let Some(edge) = ui::EDGE_PRESETS.get(id.wrapping_sub(ui::menu::EDGE) as usize) {
                    self.doc.commit(Command::SetCubeEdge(*edge));
                    self.document_replaced();
                }
                return;
            }
        };
        self.run(event_loop, action);
    }

    /// Applies display settings, from the panel or the context menu.
    fn set_display(&mut self, display: Display) {
        if display == self.display {
            return;
        }
        self.display = display;
        ui::show_display(&mut self.ui, &display);
        ui::show_history(&mut self.ui, &self.doc, &display);
        if !display.gizmo {
            self.hover_viewport(None);
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
    }

    /// Previews and commits a field's value as `command`. The field already
    /// shows the value, so the UI is not synced back.
    fn value_changed(
        &mut self,
        name: &'static str,
        change: ValueChange,
        command: fn(f64) -> Command,
    ) {
        self.editing = match change {
            ValueChange::Begin(value) | ValueChange::Preview(value) => Some((name, value)),
            ValueChange::Commit(_) | ValueChange::Cancel(_) => None,
        };
        let changed = match change {
            ValueChange::Begin(_) => false,
            ValueChange::Preview(value) => {
                self.doc.preview(command(value));
                true
            }
            ValueChange::Commit(value) => {
                self.doc.commit(command(value));
                ui::show_history(&mut self.ui, &self.doc, &self.display);
                true
            }
            ValueChange::Cancel(_) => self.doc.cancel(),
        };
        if changed {
            self.redraw.mark(RedrawFlags::DOCUMENT);
        }
    }

    /// A document change that did not come from the UI: undo or redo.
    fn document_replaced(&mut self) {
        ui::show_document(&mut self.ui, &self.doc);
        ui::show_history(&mut self.ui, &self.doc, &self.display);
        self.redraw.mark(RedrawFlags::DOCUMENT);
    }

    /// Starts or ends the pointer grab a UI drag asks for.
    fn sync_ui_grab(&mut self, event_loop: &ActiveEventLoop) {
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
    fn shortcut(&mut self, event_loop: &ActiveEventLoop, key: &KeyEvent) -> bool {
        let Some(code) = shortcut_key(key) else {
            return false;
        };
        let chord = Chord {
            key: code,
            modifiers: self.modifiers,
        };
        let action = match &self.modal {
            Some(modal) => self
                .shortcuts
                .lookup(&[modal.context(), Context::Global], chord),
            None => self.shortcuts.lookup(&[Context::Global], chord),
        };
        let Some(action) = action else {
            return false;
        };
        if key.state == ElementState::Pressed && !key.repeat {
            self.run(event_loop, action);
        }
        true
    }

    fn run(&mut self, event_loop: &ActiveEventLoop, action: Action) {
        match action {
            Action::ResetView => {
                self.camera = OrbitCamera::default();
                self.redraw.mark(RedrawFlags::CAMERA);
            }
            Action::View(view) => {
                self.camera.look(view);
                self.redraw.mark(RedrawFlags::CAMERA);
            }
            Action::ToggleFullscreen => {
                if let Some(window) = &self.window {
                    let fullscreen = match window.fullscreen() {
                        Some(_) => None,
                        None => Some(Fullscreen::Borderless(None)),
                    };
                    window.set_fullscreen(fullscreen);
                }
            }
            Action::TogglePanel => ui::toggle_panel(&mut self.ui),
            Action::CancelModal => self.end_modal(event_loop, true),
            Action::Undo => {
                if self.doc.undo() {
                    self.document_replaced();
                }
            }
            Action::Redo => {
                if self.doc.redo() {
                    self.document_replaced();
                }
            }
        }
    }

    fn start_orbit(&mut self, event_loop: &ActiveEventLoop) {
        self.ui.clear_hover();
        self.hover_viewport(None);
        let Some(window) = &self.window else {
            return;
        };
        self.modal = Some(Modal::Orbit {
            camera: self.camera,
            grab: PointerGrab::start(window, event_loop, self.cursor),
        });
    }

    /// Ends the running modal; `cancel` undoes what it did.
    fn end_modal(&mut self, event_loop: &ActiveEventLoop, cancel: bool) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        if let Some(window) = &self.window {
            modal.grab().end(window, event_loop);
        }
        match modal {
            Modal::Orbit { camera, .. } if cancel => {
                self.camera = camera;
                self.redraw.mark(RedrawFlags::CAMERA);
            }
            Modal::Orbit { .. } => {}
        }
        // No hover test ran meanwhile.
        self.cursor = modal.grab().origin;
        self.pointer_moved();
    }

    /// Input while a modal runs. The UI gets none of it.
    fn modal_event(&mut self, event_loop: &ActiveEventLoop, event: &WindowEvent) {
        match event {
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Middle,
                ..
            } => self.end_modal(event_loop, false),
            WindowEvent::KeyboardInput { event, .. } => {
                self.shortcut(event_loop, event);
            }
            _ => {}
        }
    }
}

fn is_input(event: &WindowEvent) -> bool {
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

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let attributes = Window::default_attributes()
            .with_title("cad")
            .with_inner_size(PhysicalSize::new(1600, 1000))
            .with_theme(Some(Theme::Dark))
            // Shown after the renderer exists, so Windows never shows a white window.
            .with_visible(false);
        let window = event_loop.create_window(attributes).unwrap();
        // Raw motion is only read during a pointer grab; otherwise every mouse
        // move anywhere on the desktop would wake the loop.
        event_loop.listen_device_events(DeviceEvents::Never);

        self.renderer = Some(Renderer::create(&window, &self.font.images[0]));
        self.ui.set_scale_factor(window.scale_factor() as f32);
        self.size = window.inner_size();
        self.ui.resize(self.size.into());

        window.set_visible(true);
        self.window = Some(window);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match &event {
            WindowEvent::RedrawRequested => return self.draw(),
            WindowEvent::Resized(size) => {
                self.size = *size;
                self.redraw.mark(RedrawFlags::SURFACE);
                return;
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.ui.set_scale_factor(*scale_factor as f32);
                // The overlay is drawn at the new scale too; the size follows in `Resized`.
                self.redraw.mark(RedrawFlags::UI | RedrawFlags::OVERLAY);
                return;
            }
            WindowEvent::CloseRequested => return event_loop.exit(),
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::Focused(false) => {
                self.end_modal(event_loop, false);
                self.ui.cancel_capture();
            }
            _ => {}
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
        if let WindowEvent::KeyboardInput { event: key, .. } = &event {
            if !used {
                self.shortcut(event_loop, key);
            }
            return;
        }

        if let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Middle,
            ..
        } = event
            && self.ui.hovered_canvas() == Some(VIEWPORT_CANVAS)
        {
            self.start_orbit(event_loop);
        }
        if let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Right,
            ..
        } = event
            && self.ui.hovered_canvas() == Some(VIEWPORT_CANVAS)
        {
            let at = Vec2::new(self.cursor.x as f32, self.cursor.y as f32);
            let entries = ui::context_menu(&self.doc, &self.display, ui::panel_shown(&mut self.ui));
            self.ui.open_menu(entries, at, ui::CONTEXT_MENU);
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        let DeviceEvent::MouseMotion { delta: (dx, dy) } = event else {
            return;
        };
        if let Some(Modal::Orbit { .. }) = self.modal {
            self.camera.orbit(dx, dy);
            self.redraw.mark(RedrawFlags::CAMERA);
        } else if self.ui_grab.is_some() {
            self.ui.pointer_motion(dx, dy);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.stats.wakeup();
        self.flush_move();
        self.handle_ui_events(event_loop);
        self.sync_ui_grab(event_loop);
        let hovered = self.renderer.as_ref().and_then(Renderer::gizmo_hovered);
        self.status
            .update(&mut self.ui, self.modal.as_ref(), self.editing, hovered);
        // After input and after a frame's layout, both of which can move the
        // hover. A hover alone dirties nothing, so this cannot wait for `draw`.
        if let Some(window) = &self.window {
            self.ui.apply_cursor(window);
        }

        let (needs_frame, control_flow) = self.redraw.before_wait(&mut self.ui, Instant::now());
        event_loop.set_control_flow(control_flow);

        // A minimized window presents nothing, so asking would only spin.
        let visible = self.size.width > 0 && self.size.height > 0;
        if needs_frame
            && visible
            && let Some(window) = &self.window
        {
            window.request_redraw();
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        println!("{}", self.stats.summary());
        if let Some(renderer) = &mut self.renderer {
            renderer.destroy();
        }
    }
}

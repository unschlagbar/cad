//! Modal input: while a modal runs it receives every input event and the UI
//! none, until it finishes or is cancelled.

use winit::{
    dpi::PhysicalPosition,
    event::{ElementState, KeyEvent, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, DeviceEvents},
    keyboard::{Key, NamedKey},
    window::{CursorGrabMode, Window},
};

use super::{
    App,
    extrude::ExtrudeTool,
    pull::PullTool,
    properties::LastOp,
    revolve::{AxisPick, RevolveTool},
    redraw::RedrawFlags,
    shortcuts::Context,
    tool_input::{Keys, TYPED, Typed},
    transform::TransformTool,
};
use crate::{
    math::Vec3,
    render::{OrbitCamera, ViewPreset},
};

/// How far a press on the view widget may move and still be a click, in
/// raw motion.
const CLICK_SLOP: f64 = 3.0;

pub enum Modal {
    /// A middle drag over the viewport, or a left drag on the view widget,
    /// that moves the camera.
    Camera {
        drag: CameraDrag,
        /// Restored on cancel.
        camera: OrbitCamera,
        grab: PointerGrab,
        /// The button whose release ends it.
        button: MouseButton,
        /// A press on a ball of the view widget: released within
        /// `CLICK_SLOP`, it is a click, which looks along the ball's axis.
        click: Option<ViewPreset>,
        /// How far the pointer moved, the raw motion summed per axis.
        moved: f64,
    },
    /// `B`: a left drag draws a box, and what is visible in it is selected
    /// on release, or deselected with Shift.
    BoxSelect {
        /// Where the drag started, once it did.
        start: Option<PhysicalPosition<f64>>,
    },
    /// `G`, `R` or `S` on the selected bodies, previewed in the document
    /// until it is confirmed or cancelled.
    Transform {
        tool: Box<TransformTool>,
        grab: PointerGrab,
    },
    /// `E` on regions of a sketch, previewed in the document until it is
    /// confirmed or cancelled.
    Extrude {
        tool: Box<ExtrudeTool>,
        grab: PointerGrab,
    },
    /// `G` on a side of an extrude: the dimension that places its curve,
    /// previewed in the document until it is confirmed or cancelled.
    Pull {
        tool: Box<PullTool>,
        grab: PointerGrab,
    },
    /// `Shift+R` without a selected line: a click on one is the axis.
    RevolveAxis(AxisPick),
    /// `Shift+R` on regions of a sketch around a line of it, previewed in
    /// the document until it is confirmed or cancelled.
    Revolve {
        tool: Box<RevolveTool>,
        grab: PointerGrab,
    },
}

/// What a camera drag does: middle alone orbits, with Shift pans, with Ctrl
/// zooms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CameraDrag {
    /// Around `pivot`, which stays where it is on screen: the view centre.
    Orbit {
        pivot: Vec3,
    },
    Pan,
    Zoom,
}

impl Modal {
    /// The shortcut contexts while the modal runs, the most specific first.
    /// A tool that previews in the document shadows every global key: undo
    /// or a view change would pull the document or the view from under it.
    pub fn contexts(&self) -> &'static [Context] {
        match self {
            Self::Camera { .. } => &[Context::Camera, Context::Global],
            Self::BoxSelect { .. } => &[Context::BoxSelect, Context::Global],
            Self::Transform { .. } => &[Context::Transform],
            Self::Extrude { .. } => &[Context::Extrude],
            Self::Pull { .. } => &[Context::Pull],
            Self::RevolveAxis(_) | Self::Revolve { .. } => &[Context::Revolve],
        }
    }

    /// The pointer grab of a modal that reads raw motion.
    pub fn grab(&self) -> Option<&PointerGrab> {
        match self {
            Self::Camera { grab, .. }
            | Self::Transform { grab, .. }
            | Self::Extrude { grab, .. }
            | Self::Pull { grab, .. }
            | Self::Revolve { grab, .. } => Some(grab),
            Self::BoxSelect { .. } | Self::RevolveAxis(_) => None,
        }
    }

    /// The value typed into a tool.
    fn typed(&mut self) -> Option<&mut Typed> {
        match self {
            Self::Transform { tool, .. } => Some(&mut tool.typed),
            Self::Extrude { tool, .. } => Some(&mut tool.typed),
            Self::Pull { tool, .. } => Some(&mut tool.typed),
            Self::Revolve { tool, .. } => Some(&mut tool.typed),
            Self::Camera { .. } | Self::BoxSelect { .. } | Self::RevolveAxis(_) => None,
        }
    }
}

/// The cursor hidden and held in the window while a drag reads raw motion,
/// so the drag never stops at the screen edge. Only a focused window takes
/// the cursor: one in the background (a test run) leaves it to the app in use.
pub struct PointerGrab {
    /// Where the cursor returns when the grab ends.
    pub origin: PhysicalPosition<f64>,
    /// Whether the cursor was taken.
    held: bool,
}

impl PointerGrab {
    pub fn start(
        window: &Window,
        event_loop: &ActiveEventLoop,
        origin: PhysicalPosition<f64>,
    ) -> Self {
        let held = window.has_focus();
        if held {
            // Locked keeps the cursor still (Wayland, macOS); Windows and X11
            // only confine it. Either way the deltas come from
            // `DeviceEvent::MouseMotion`.
            let grabbed = window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined));
            if let Err(error) = grabbed {
                eprintln!("cursor grab failed: {error}");
            }
            window.set_cursor_visible(false);
            event_loop.listen_device_events(DeviceEvents::WhenFocused);
        }
        Self { origin, held }
    }

    pub fn end(&self, window: &Window, event_loop: &ActiveEventLoop) {
        if !self.held {
            return;
        }
        event_loop.listen_device_events(DeviceEvents::Never);
        // Not supported on Wayland, where a locked cursor never moved anyway.
        let _ = window.set_cursor_position(self.origin);
        let _ = window.set_cursor_grab(CursorGrabMode::None);
        window.set_cursor_visible(true);
    }
}

impl App {
    /// Input while a modal runs. The UI gets none of it.
    pub(super) fn modal_event(&mut self, event_loop: &ActiveEventLoop, event: &WindowEvent) {
        if let WindowEvent::KeyboardInput { event, .. } = event {
            if !self.type_into_tool(event) {
                self.shortcut(event_loop, event);
            }
            return;
        }
        let pressed = |button, state| {
            matches!(event, WindowEvent::MouseInput { state: s, button: b, .. } if *b == button && *s == state)
        };
        match &mut self.modal {
            Some(Modal::Camera { button, .. }) => {
                if pressed(*button, ElementState::Released) {
                    self.end_modal(event_loop, false);
                }
            }
            Some(Modal::BoxSelect { start }) => {
                if let WindowEvent::CursorMoved { position, .. } = event {
                    self.cursor = *position;
                    if start.is_some() {
                        self.redraw.mark(RedrawFlags::OVERLAY);
                    }
                } else if pressed(MouseButton::Left, ElementState::Pressed) {
                    *start = Some(self.cursor);
                    self.redraw.mark(RedrawFlags::OVERLAY);
                } else if pressed(MouseButton::Left, ElementState::Released) && start.is_some() {
                    self.finish_box_select(event_loop);
                } else if pressed(MouseButton::Right, ElementState::Pressed) {
                    self.end_modal(event_loop, true);
                }
            }
            Some(Modal::Transform { tool, .. }) => {
                // A drag from a gizmo handle ends with its release.
                let confirm = match tool.drag {
                    true => ElementState::Released,
                    false => ElementState::Pressed,
                };
                if pressed(MouseButton::Left, confirm) {
                    self.end_modal(event_loop, false);
                } else if pressed(MouseButton::Right, ElementState::Pressed) {
                    self.end_modal(event_loop, true);
                }
            }
            Some(Modal::Extrude { .. } | Modal::Pull { .. } | Modal::Revolve { .. }) => {
                if pressed(MouseButton::Left, ElementState::Pressed) {
                    self.end_modal(event_loop, false);
                } else if pressed(MouseButton::Right, ElementState::Pressed) {
                    self.end_modal(event_loop, true);
                }
            }
            Some(Modal::RevolveAxis(_)) => {
                if let WindowEvent::CursorMoved { position, .. } = event {
                    self.pick_axis_moved(*position);
                } else if pressed(MouseButton::Left, ElementState::Pressed) {
                    self.pick_axis_clicked(event_loop);
                } else if pressed(MouseButton::Right, ElementState::Pressed) {
                    self.end_modal(event_loop, true);
                }
            }
            None => {}
        }
    }

    /// Raw pointer motion, real or from the budget run: it comes only
    /// during a pointer grab, of a modal or a UI drag.
    pub(super) fn mouse_motion(&mut self, dx: f64, dy: f64) {
        match self.modal {
            Some(Modal::Camera { drag, click, ref mut moved, .. }) => {
                *moved += dx.abs() + dy.abs();
                // A press on a ball moves nothing until it is a drag.
                if click.is_none() || *moved > CLICK_SLOP {
                    self.drag_camera(drag, dx, dy);
                }
            }
            Some(Modal::Transform { .. }) => self.move_transform(dx, dy),
            Some(Modal::Extrude { .. }) => self.move_extrude(dx, dy),
            Some(Modal::Pull { .. }) => self.move_pull(dx, dy),
            Some(Modal::Revolve { .. }) => self.move_revolve(dx, dy),
            _ if self.ui_grab.is_some() => {
                self.ui.pointer_motion(dx, dy);
            }
            _ => {}
        }
    }

    /// `B`: starts a box select.
    pub(super) fn start_box_select(&mut self) {
        self.ui.clear_hover();
        self.hover_viewport(None);
        self.modal = Some(Modal::BoxSelect { start: None });
    }

    /// Ends the running modal; `cancel` undoes what it did.
    pub(super) fn end_modal(&mut self, event_loop: &ActiveEventLoop, cancel: bool) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        if let (Some(window), Some(grab)) = (&self.window, modal.grab()) {
            grab.end(window, event_loop);
            self.cursor = grab.origin;
        }
        match modal {
            Modal::Camera { camera, .. } if cancel => {
                self.view.camera = camera;
                self.redraw.mark(RedrawFlags::CAMERA);
            }
            Modal::Camera { click: Some(preset), moved, .. } if moved <= CLICK_SLOP => self.look_along(preset),
            Modal::Camera { .. } => {}
            Modal::BoxSelect { start } => {
                if start.is_some() {
                    self.redraw.mark(RedrawFlags::OVERLAY);
                }
            }
            Modal::Transform { .. } if cancel => {
                self.doc.cancel();
                self.redraw.mark(RedrawFlags::TRANSFORMS | RedrawFlags::OVERLAY);
            }
            Modal::Transform { tool, .. } => {
                let op = LastOp::Transform {
                    start: tool.start().to_vec(),
                    pivot: tool.pivot,
                    space: tool.space(),
                    value: tool.value,
                };
                if self.commit(tool.command()) {
                    self.set_last_op(Some(op));
                }
            }
            Modal::Extrude { tool, .. } => self.end_extrude(&tool, cancel),
            Modal::Pull { tool, .. } => self.end_pull(&tool, cancel),
            Modal::RevolveAxis(_) => self.redraw.mark(RedrawFlags::OVERLAY),
            Modal::Revolve { tool, .. } => self.end_revolve(&tool, cancel),
        }
        // No hover test ran meanwhile.
        self.pointer_moved();
    }

    /// Types a key into a running tool's value: digits, a decimal point or
    /// comma, a minus, and Backspace. Returns whether it was taken; what is
    /// not goes to the shortcuts.
    pub(super) fn type_into_tool(&mut self, key: &KeyEvent) -> bool {
        let Some(typed) = self.modal.as_mut().and_then(Modal::typed) else {
            return false;
        };
        let c = match &key.logical_key {
            Key::Named(NamedKey::Backspace) => None,
            Key::Character(text) => match text.chars().collect::<Vec<_>>()[..] {
                [c] if TYPED.contains(c) => Some(c),
                _ => return false,
            },
            _ => return false,
        };
        if key.state == ElementState::Pressed {
            match c {
                Some(c) => typed.type_char(c),
                None => typed.backspace(),
            }
            self.update_tool();
        }
        true
    }

    /// Previews the running tool for the current input.
    pub(super) fn update_tool(&mut self) {
        match self.modal {
            Some(Modal::Transform { .. }) => self.update_transform(),
            Some(Modal::Extrude { .. }) => self.update_extrude(),
            Some(Modal::Pull { .. }) => self.update_pull(),
            Some(Modal::Revolve { .. }) => self.update_revolve(),
            _ => {}
        }
    }

    /// The modifiers as a running tool reads them.
    pub(super) fn tool_keys(&self) -> Keys {
        Keys { snap: self.modifiers.control_key(), fine: self.modifiers.shift_key() }
    }
}

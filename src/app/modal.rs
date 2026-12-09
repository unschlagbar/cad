//! Modal input: while a modal runs it receives every input event and the UI
//! none, until it finishes or is cancelled.

use winit::{
    dpi::PhysicalPosition,
    event_loop::{ActiveEventLoop, DeviceEvents},
    window::{CursorGrabMode, Window},
};

use super::{shortcuts::Context, transform::TransformTool};
use crate::{math::Vec3, render::OrbitCamera};

pub enum Modal {
    /// A middle-button drag over the viewport that moves the camera.
    Camera {
        drag: CameraDrag,
        /// Restored on cancel.
        camera: OrbitCamera,
        grab: PointerGrab,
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
    /// A transform shadows every global key: undo or a view change would
    /// pull the document or the view from under it.
    pub fn contexts(&self) -> &'static [Context] {
        match self {
            Self::Camera { .. } => &[Context::Camera, Context::Global],
            Self::BoxSelect { .. } => &[Context::BoxSelect, Context::Global],
            Self::Transform { .. } => &[Context::Transform],
        }
    }

    /// The pointer grab of a modal that reads raw motion.
    pub fn grab(&self) -> Option<&PointerGrab> {
        match self {
            Self::Camera { grab, .. } | Self::Transform { grab, .. } => Some(grab),
            Self::BoxSelect { .. } => None,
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

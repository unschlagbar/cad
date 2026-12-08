//! Modal input: while a modal runs it receives every input event and the UI
//! none, until it finishes or is cancelled.

use winit::{
    dpi::PhysicalPosition,
    event_loop::{ActiveEventLoop, DeviceEvents},
    window::{CursorGrabMode, Window},
};

use super::shortcuts::Context;
use crate::render::OrbitCamera;

pub enum Modal {
    /// Middle-button drag over the viewport.
    Orbit {
        /// Restored on cancel.
        camera: OrbitCamera,
        grab: PointerGrab,
    },
}

impl Modal {
    pub fn context(&self) -> Context {
        match self {
            Self::Orbit { .. } => Context::Orbit,
        }
    }

    pub fn grab(&self) -> &PointerGrab {
        match self {
            Self::Orbit { grab, .. } => grab,
        }
    }
}

/// The cursor hidden and held in the window while a drag reads raw motion,
/// so the drag never stops at the screen edge.
pub struct PointerGrab {
    /// Where the cursor returns when the grab ends.
    pub origin: PhysicalPosition<f64>,
}

impl PointerGrab {
    pub fn start(
        window: &Window,
        event_loop: &ActiveEventLoop,
        origin: PhysicalPosition<f64>,
    ) -> Self {
        // Locked keeps the cursor still (Wayland, macOS); Windows and X11 only
        // confine it. Either way the deltas come from `DeviceEvent::MouseMotion`.
        let grabbed = window
            .set_cursor_grab(CursorGrabMode::Locked)
            .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined));
        if let Err(error) = grabbed {
            eprintln!("cursor grab failed: {error}");
        }
        window.set_cursor_visible(false);
        event_loop.listen_device_events(DeviceEvents::WhenFocused);
        Self { origin }
    }

    pub fn end(&self, window: &Window, event_loop: &ActiveEventLoop) {
        event_loop.listen_device_events(DeviceEvents::Never);
        // Not supported on Wayland, where a locked cursor never moved anyway.
        let _ = window.set_cursor_position(self.origin);
        let _ = window.set_cursor_grab(CursorGrabMode::None);
        window.set_cursor_visible(true);
    }
}

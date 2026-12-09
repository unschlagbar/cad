//! What has to be redone before the next frame. A frame is drawn only when
//! something is dirty; the loop sleeps until the next event or deadline.

use std::time::Instant;

use bitflags::bitflags;
use iron_oxide::ui::Ui;

bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct RedrawFlags: u8 {
        /// The UI tree changed: relayout or recolor, and upload its draw data.
        const UI = 1;
        /// The window size changed: rebuild the swapchain and the projection.
        const SURFACE = 1 << 1;
        /// The viewport camera moved.
        const CAMERA = 1 << 2;
        /// Overlay content changed on its own, such as a handle's hover.
        const OVERLAY = 1 << 3;
        /// Bodies or their shapes changed: upload the meshes of new shapes.
        const GEOMETRY = 1 << 4;
        /// Body transforms changed: rewrite the instance data.
        const TRANSFORMS = 1 << 5;
        /// The selection or what a click would select changed: the highlights.
        const SELECTION = 1 << 6;
    }
}

#[derive(Default)]
pub struct Redraw {
    dirty: RedrawFlags,
}

impl Redraw {
    pub fn mark(&mut self, flags: RedrawFlags) {
        self.dirty |= flags;
    }

    /// Whether any of `flags` waits for a frame.
    pub fn pending(&self, flags: RedrawFlags) -> bool {
        self.dirty.intersects(flags)
    }

    /// Runs the UI's due deadlines and collects its dirty state. Returns
    /// whether a frame is needed and the UI's next deadline.
    pub fn before_wait(&mut self, ui: &mut Ui, now: Instant) -> (bool, Option<Instant>) {
        ui.run_due(now);
        if ui.is_dirty() {
            self.dirty |= RedrawFlags::UI;
        }
        (!self.dirty.is_empty(), ui.next_deadline())
    }

    /// Takes the flags for the frame about to be drawn.
    pub fn take(&mut self, ui: &Ui) -> RedrawFlags {
        // Events handled since `before_wait` can have dirtied the UI.
        if ui.is_dirty() {
            self.dirty |= RedrawFlags::UI;
        }
        std::mem::take(&mut self.dirty)
    }
}

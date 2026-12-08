//! The status line: what is happening or under the cursor, and the keys that
//! apply to it.

use std::fmt::Write;

use iron_oxide::ui::Ui;

use super::modal::Modal;
use crate::{render::Handle, ui};

const SEPARATOR: &str = "   ·   ";

/// A value being dragged or typed: its field's name and current value.
pub type Editing = (&'static str, f64);

#[derive(Default)]
pub struct StatusLine {
    /// Built afresh on every update and compared with what the UI shows, so
    /// an unchanged status costs neither a relayout nor an allocation.
    text: String,
}

impl StatusLine {
    pub fn update(
        &mut self,
        ui: &mut Ui,
        modal: Option<&Modal>,
        editing: Option<Editing>,
        hovered: Option<Handle>,
    ) {
        self.text.clear();
        let t = &mut self.text;
        let _ = match (modal, editing, hovered) {
            (Some(Modal::Orbit { .. }), ..) => write!(t, "Orbit{SEPARATOR}Esc cancel"),
            (None, Some((name, value)), _) => write!(
                t,
                "{name} {value:.2}{SEPARATOR}Shift fine{SEPARATOR}Ctrl snap{SEPARATOR}Esc cancel"
            ),
            (None, None, Some(handle)) => write!(t, "{} handle", handle_name(handle)),
            (None, None, None) => write!(
                t,
                "Middle drag orbit{SEPARATOR}Home reset view{SEPARATOR}N panel{SEPARATOR}Ctrl+Z undo{SEPARATOR}Ctrl+Y redo"
            ),
        };
        ui::show_status(ui, &self.text);
    }
}

fn handle_name(handle: Handle) -> &'static str {
    match handle {
        Handle::X => "X axis",
        Handle::Y => "Y axis",
        Handle::Z => "Z axis",
        Handle::Center => "Centre",
    }
}

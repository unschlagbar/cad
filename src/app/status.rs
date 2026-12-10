//! The status line: what is happening or under the cursor, and the keys that
//! apply to it.

use std::{
    fmt::Write,
    time::{Duration, Instant},
};

use iron_oxide::ui::Ui;

use super::{
    modal::{CameraDrag, Modal},
    transform::{TransformTool, axis_name},
};
use crate::{
    doc::{Derived, Selected, Selection, Space},
    kernel::Element,
    render::{Display, Handle},
    ui,
};

const SEPARATOR: &str = "   ·   ";
/// A computation shorter than this goes unmentioned.
const COMPUTING_SHOWN_AFTER: Duration = Duration::from_millis(500);

#[derive(Default)]
pub struct StatusLine {
    /// Built afresh on every update and compared with what the UI shows, so
    /// an unchanged status costs neither a relayout nor an allocation.
    text: String,
}

impl StatusLine {
    /// `hover` is what a click would select.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        modal: Option<&Modal>,
        handle: Option<Handle>,
        hover: Option<Hovered>,
        selection: &Selection,
        display: &Display,
        derived: &Derived,
        now: Instant,
    ) {
        self.text.clear();
        let t = &mut self.text;
        let running = derived.running_since().map(|since| now - since);
        let _ = match running {
            Some(running) if running >= COMPUTING_SHOWN_AFTER => {
                write!(t, "Computing {} s{SEPARATOR}", running.as_secs())
            }
            _ if derived.failed() => write!(t, "A boolean could not be computed{SEPARATOR}"),
            _ => Ok(()),
        };
        let _ = match modal {
            Some(Modal::Camera { drag, .. }) => {
                let name = match drag {
                    CameraDrag::Orbit { .. } => "Orbit",
                    CameraDrag::Pan => "Pan",
                    CameraDrag::Zoom => "Zoom",
                };
                write!(t, "{name}{SEPARATOR}Esc cancel")
            }
            Some(Modal::Transform { tool, .. }) => transforming(t, tool, display),
            Some(Modal::BoxSelect { .. }) => write!(
                t,
                "Box select{SEPARATOR}Drag a box{SEPARATOR}Shift deselect{SEPARATOR}Esc cancel"
            ),
            None => {
                let _ = write!(t, "{}", selection.mode().name());
                if !selection.is_empty() {
                    let _ = write!(t, "{SEPARATOR}{} selected", selection.items().len());
                }
                let _ = write!(t, "{SEPARATOR}");
                match (handle, hover) {
                    (Some(handle), _) => write!(t, "{} handle", handle_name(handle)),
                    (None, Some(hover)) => hovered(t, hover),
                    (None, None) => write!(
                        t,
                        "Click select{SEPARATOR}Shift toggle{SEPARATOR}Alt edge chain{SEPARATOR}B box{SEPARATOR}A all{SEPARATOR}1-4 mode{SEPARATOR}G/R/S move, rotate, scale{SEPARATOR}Shift+D duplicate{SEPARATOR}X delete{SEPARATOR}Middle drag orbit{SEPARATOR}Shift pan{SEPARATOR}Ctrl zoom{SEPARATOR}Shift+A add"
                    ),
                }
            }
        };
        ui::show_status(ui, &self.text);
    }
}

/// When the status line changes next by itself: a computation becomes
/// worth mentioning, or its seconds count up.
pub fn deadline(derived: &Derived, now: Instant) -> Option<Instant> {
    let since = derived.running_since()?;
    let shown = since + COMPUTING_SHOWN_AFTER;
    if now < shown {
        return Some(shown);
    }
    Some(since + Duration::from_secs((now - since).as_secs() + 1))
}

fn transforming(t: &mut String, tool: &TransformTool, display: &Display) -> std::fmt::Result {
    write!(t, "{}{SEPARATOR}", tool.tool.name())?;
    match tool.constraint {
        None => write!(t, "Free")?,
        Some(c) => {
            let space = match c.space {
                Space::Global => "global",
                Space::Local => "local",
            };
            match c.plane {
                false => write!(t, "{} {space}", axis_name(c.axis))?,
                true => {
                    let (a, b) = [(1, 2), (0, 2), (0, 1)][c.axis];
                    write!(t, "{}{} plane {space}", axis_name(a), axis_name(b))?
                }
            }
        }
    }
    write!(t, "{SEPARATOR}")?;
    tool.write_value(t, display);
    write!(
        t,
        "{SEPARATOR}X Y Z axis{SEPARATOR}Shift+axis plane{SEPARATOR}Type a value{SEPARATOR}Ctrl snap{SEPARATOR}Shift fine{SEPARATOR}Enter confirm{SEPARATOR}Esc cancel"
    )
}

/// What a click would select, with its names: the body's (its shape's, or
/// its boolean's), and for a face, the face's on the solid it comes from.
pub struct Hovered {
    pub body: &'static str,
    pub item: Selected,
    pub face: Option<&'static str>,
}

fn hovered(t: &mut String, hover: Hovered) -> std::fmt::Result {
    let name = hover.body;
    match hover.item {
        Selected::Body(_) => write!(t, "{name}"),
        Selected::Element(_, Element::Face(_)) => {
            write!(t, "{name}: face {}", hover.face.unwrap_or_default())
        }
        Selected::Element(_, Element::Edge(i)) => write!(t, "{name}: edge {}", i + 1),
        Selected::Element(_, Element::Vertex(i)) => write!(t, "{name}: vertex {}", i + 1),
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

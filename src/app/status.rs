//! The status line: what is happening or under the cursor, and the keys that
//! apply to it.

use std::fmt::Write;

use iron_oxide::ui::Ui;

use super::{
    modal::{CameraDrag, Modal},
    transform::{TransformTool, axis_name},
};
use crate::{
    doc::{Selected, Selection, Space},
    kernel::{Element, Shape},
    render::{Display, Handle},
    ui,
};

const SEPARATOR: &str = "   ·   ";

#[derive(Default)]
pub struct StatusLine {
    /// Built afresh on every update and compared with what the UI shows, so
    /// an unchanged status costs neither a relayout nor an allocation.
    text: String,
}

impl StatusLine {
    /// `hover` is what a click would select, with its body's shape.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        modal: Option<&Modal>,
        handle: Option<Handle>,
        hover: Option<(Shape, Selected)>,
        selection: &Selection,
        display: &Display,
    ) {
        self.text.clear();
        let t = &mut self.text;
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
                    (None, Some((shape, item))) => hovered(t, shape, item),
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

fn hovered(t: &mut String, shape: Shape, item: Selected) -> std::fmt::Result {
    let name = shape.name();
    match item {
        Selected::Body(_) => write!(t, "{name}"),
        Selected::Element(_, Element::Face(i)) => {
            write!(t, "{name}: face {}", shape.face_names()[i as usize])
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

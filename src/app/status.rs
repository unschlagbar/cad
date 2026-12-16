//! The status line: what is happening or under the cursor, and the keys that
//! apply to it.

use std::{
    fmt::Write,
    time::{Duration, Instant},
};

use iron_oxide::ui::Ui;

use super::{
    extrude::ExtrudeTool,
    pull::PullTool,
    revolve::RevolveTool,
    modal::{CameraDrag, Modal},
    sketching::SketchMode,
    transform::{TransformTool, axis_name},
    waiting::Waiting,
};
use crate::{
    doc::{Document, FaceName, Selected, Selection, Space},
    kernel::Element,
    render::{Display, Handle},
    ui,
};

const SEPARATOR: &str = "   ·   ";
/// Work shorter than this goes unmentioned.
const SHOWN_AFTER: Duration = Duration::from_millis(500);

/// Work beside the input: what runs and since when, and what the last of it
/// left to say.
pub struct Background<'a> {
    /// A file being read or written: what is done to it, its name, and
    /// since when.
    pub file: Option<(&'a str, &'a str, Instant)>,
    /// Derived geometry being computed.
    pub computing: Option<Instant>,
    pub notice: Option<&'a str>,
}

#[derive(Default)]
pub struct StatusLine {
    /// Built afresh on every update and compared with what the UI shows, so
    /// an unchanged status costs neither a relayout nor an allocation.
    text: String,
}

impl StatusLine {
    /// `hover` is what a click would select, or put a hole in while the
    /// Hole tool waits.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        modal: Option<&Modal>,
        waiting: Option<&Waiting>,
        sketching: Option<&SketchMode>,
        handle: Option<Handle>,
        hover: Option<Hovered>,
        selection: &Selection,
        display: &Display,
        background: &Background,
        now: Instant,
    ) {
        self.text.clear();
        let t = &mut self.text;
        let shown = |since: Instant| mentioned(since, now).then_some(now - since);
        let _ = match (background.file, background.computing) {
            (Some((doing, name, since)), _) if let Some(d) = shown(since) => {
                write!(t, "{doing} {name} {} s, Esc cancels{SEPARATOR}", d.as_secs())
            }
            (_, Some(since)) if let Some(d) = shown(since) => {
                write!(t, "Computing {} s, Esc cancels{SEPARATOR}", d.as_secs())
            }
            _ => match background.notice {
                Some(notice) => write!(t, "{notice}{SEPARATOR}"),
                None => Ok(()),
            },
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
            Some(Modal::Extrude { tool, .. }) => extruding(t, tool, display),
            Some(Modal::Pull { tool, .. }) => pulling(t, tool, display),
            Some(Modal::RevolveAxis(pick)) => match pick.hovered {
                Some(_) => write!(t, "Revolve{SEPARATOR}Click to turn around this line{SEPARATOR}Esc cancel"),
                None => write!(t, "Revolve{SEPARATOR}Click a line of the sketch as the axis{SEPARATOR}Esc cancel"),
            },
            Some(Modal::Revolve { tool, .. }) => revolving(t, tool, display),
            Some(Modal::BoxSelect { .. }) => write!(
                t,
                "Box select{SEPARATOR}Drag a box{SEPARATOR}Shift deselect{SEPARATOR}Esc cancel"
            ),
            None if let Some(mode) = sketching => mode.write_status(t, SEPARATOR),
            None if let Some(Waiting::Hole) = waiting => {
                let _ = write!(t, "Hole{SEPARATOR}");
                match hover {
                    Some(hover) => hovered(t, hover),
                    None => write!(t, "Click a face{SEPARATOR}Esc cancel"),
                }
            }
            None if let Some(Waiting::Axis { hovered }) = waiting => match hovered {
                Some(_) => write!(t, "Axis{SEPARATOR}Click to turn around this line{SEPARATOR}Esc ends"),
                None => write!(t, "Axis{SEPARATOR}Click a line of the sketch{SEPARATOR}Esc ends"),
            },
            None if let Some(Waiting::Regions) = waiting => {
                write!(t, "Regions{SEPARATOR}Click a region to add or take it out{SEPARATOR}Esc ends")
            }
            None if let Some(Waiting::Body) = waiting => {
                write!(t, "Body{SEPARATOR}Click the body to join, cut or intersect{SEPARATOR}Esc ends")
            }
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

/// Whether work running since `since` is long enough to be mentioned, and
/// so to be cancelled.
pub fn mentioned(since: Instant, now: Instant) -> bool {
    now - since >= SHOWN_AFTER
}

/// When the status line changes next by itself: work becomes worth
/// mentioning, or its seconds count up.
pub fn deadline(background: &Background, now: Instant) -> Option<Instant> {
    let since = background.file.map(|(.., since)| since).or(background.computing)?;
    let shown = since + SHOWN_AFTER;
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

fn extruding(t: &mut String, tool: &ExtrudeTool, display: &Display) -> std::fmt::Result {
    write!(t, "Extrude{SEPARATOR}{}{SEPARATOR}", tool.values.sweep.op.name())?;
    if tool.values.symmetric {
        write!(t, "Symmetric{SEPARATOR}")?;
    }
    match tool.values.through {
        true => write!(t, "Through{SEPARATOR}Drag the way")?,
        false => tool.write_value(t, display),
    }
    write!(
        t,
        "{SEPARATOR}N new{SEPARATOR}J join{SEPARATOR}X cut{SEPARATOR}I intersect{SEPARATOR}S symmetric{SEPARATOR}T through{SEPARATOR}Type a value{SEPARATOR}Ctrl snap{SEPARATOR}Shift fine{SEPARATOR}Enter confirm{SEPARATOR}Esc cancel"
    )
}

fn pulling(t: &mut String, tool: &PullTool, display: &Display) -> std::fmt::Result {
    write!(t, "Push and pull{SEPARATOR}{} ", tool.name)?;
    tool.write_value(t, display);
    if let Some(error) = &tool.error {
        write!(t, "{SEPARATOR}{error}")?;
    }
    write!(t, "{SEPARATOR}Type a value{SEPARATOR}Ctrl snap{SEPARATOR}Shift fine{SEPARATOR}Enter confirm{SEPARATOR}Esc cancel")
}

fn revolving(t: &mut String, tool: &RevolveTool, display: &Display) -> std::fmt::Result {
    write!(t, "Revolve{SEPARATOR}{}{SEPARATOR}", tool.values.sweep.op.name())?;
    tool.write_value(t, display.decimals);
    if let Some(error) = &tool.error {
        write!(t, "{SEPARATOR}{error}")?;
    }
    write!(
        t,
        "{SEPARATOR}N new{SEPARATOR}J join{SEPARATOR}X cut{SEPARATOR}I intersect{SEPARATOR}Type an angle{SEPARATOR}Ctrl snap{SEPARATOR}Shift fine{SEPARATOR}Enter confirm{SEPARATOR}Esc cancel"
    )
}

/// What a click would select, with its names: the body's (its shape's, or
/// its boolean's), and for a face, the face's on the solid it comes from.
pub struct Hovered<'a> {
    pub body: &'a str,
    pub item: Selected,
    pub face: Option<FaceName>,
}

impl<'a> Hovered<'a> {
    /// What the status line names for `item` of `doc`.
    pub fn of(doc: &'a Document, item: Selected) -> Option<Self> {
        let body = match item {
            Selected::Plane(plane) => plane.name(),
            Selected::Region(..) => "Sketch",
            _ => doc.body(item.body()?)?.name(),
        };
        let face = match item {
            Selected::Element(id, Element::Face(face)) => {
                let (solid, face) = doc.face_source(id, face)?;
                Some(doc.solid(solid)?.source.face_name(face))
            }
            _ => None,
        };
        Some(Hovered { body, item, face })
    }
}

fn hovered(t: &mut String, hover: Hovered) -> std::fmt::Result {
    let name = hover.body;
    match hover.item {
        Selected::Body(_) => write!(t, "{name}"),
        Selected::Element(_, Element::Face(_)) => {
            match hover.face {
                Some(face) => write!(t, "{name}: face {face}"),
                None => write!(t, "{name}: face"),
            }
        }
        Selected::Element(_, Element::Edge(i)) => write!(t, "{name}: edge {}", i + 1),
        Selected::Element(_, Element::Vertex(i)) => write!(t, "{name}: vertex {}", i + 1),
        Selected::Region(..) => write!(t, "{name}: region"),
        Selected::Plane(_) => write!(t, "{name} plane"),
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

//! The document: what the user builds. It changes only through [`Command`]s,
//! and every committed command is one undo step.

mod selection;
mod transform;

pub use selection::{PickMode, Selected, Selection, select_all};
pub use transform::{Space, TransformValue, transformed};

use std::fmt;

use crate::kernel::Shape;
use crate::math::{Transform, Vec3, bounding_sphere};

/// Names a body for the document's whole life: an id is never given out twice,
/// not even after its body was removed and the removal undone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BodyId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    pub id: BodyId,
    pub shape: Shape,
    pub transform: Transform,
}

impl Body {
    /// A sphere around the body: its shape's, placed and scaled.
    pub fn bounding_sphere(&self) -> (Vec3, f64) {
        let s = self.transform.scale;
        let scale = s.x.abs().max(s.y.abs()).max(s.z.abs());
        (
            self.transform.translation,
            self.shape.bounding_radius() * scale,
        )
    }
}

/// A change to the document. Applying one returns its inverse.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Bodies with ids from [`Document::new_body`].
    AddBodies(Vec<Body>),
    RemoveBodies(Vec<BodyId>),
    SetTransforms(Vec<(BodyId, Transform)>),
    SetShape(BodyId, Shape),
}

/// The name of a command in the history.
impl fmt::Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let count = |f: &mut fmt::Formatter, verb: &str, n: usize| match n {
            1 => write!(f, "{verb} body"),
            n => write!(f, "{verb} {n} bodies"),
        };
        match self {
            Command::AddBodies(bodies) => match bodies[..] {
                [body] => write!(f, "Add {}", body.shape.name()),
                _ => count(f, "Add", bodies.len()),
            },
            Command::RemoveBodies(ids) => count(f, "Delete", ids.len()),
            Command::SetTransforms(moves) => count(f, "Transform", moves.len()),
            Command::SetShape(_, shape) => write!(f, "Change {}", shape.name()),
        }
    }
}

pub struct Document {
    /// Sorted by id.
    bodies: Vec<Body>,
    next_id: u64,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The inverse of the first preview since the last commit or cancel: it
    /// restores the state from before the preview began. Previews between two
    /// commits change the same values, so later inverses are not needed.
    preview: Option<Command>,
}

#[derive(Clone)]
struct Step {
    forward: Command,
    inverse: Command,
}

impl Document {
    /// A document without bodies.
    pub fn empty() -> Self {
        Self {
            bodies: Vec::new(),
            next_id: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            preview: None,
        }
    }

    pub fn bodies(&self) -> &[Body] {
        &self.bodies
    }

    pub fn body(&self, id: BodyId) -> Option<&Body> {
        self.find(id).ok().map(|i| &self.bodies[i])
    }

    /// A sphere around every body. `None` without bodies.
    pub fn bounds(&self) -> Option<(Vec3, f64)> {
        bounding_sphere(self.bodies.iter().map(Body::bounding_sphere))
    }

    /// A body with a fresh id, not yet in the document: add it with
    /// [`Command::AddBodies`].
    pub fn new_body(&mut self, shape: Shape, transform: Transform) -> Body {
        let id = BodyId(self.next_id);
        self.next_id += 1;
        Body {
            id,
            shape,
            transform,
        }
    }

    /// Applies `command` without recording it: a live preview, followed by
    /// [`Document::commit`] or [`Document::cancel`].
    pub fn preview(&mut self, command: Command) {
        let inverse = self.apply(command);
        self.preview.get_or_insert(inverse);
    }

    /// Applies `command` and records it as one undo step, together with the
    /// preview before it, if any. A command that changes nothing records
    /// nothing. Returns whether it recorded a step.
    pub fn commit(&mut self, command: Command) -> bool {
        let inverse = self.apply(command.clone());
        let inverse = self.preview.take().unwrap_or(inverse);
        if unchanged(&command, &inverse) {
            return false;
        }
        self.undo.push(Step {
            forward: command,
            inverse,
        });
        self.redo.clear();
        true
    }

    /// Replaces the last undo step's command with `command`, which must
    /// change the same values, so the step's inverse still undoes it: the
    /// values of a step change after it was made. Cancels a running preview;
    /// returns whether there was a step.
    pub fn amend(&mut self, command: Command) -> bool {
        self.cancel();
        let Some(step) = self.undo.last_mut() else {
            return false;
        };
        let inverse = step.inverse.clone();
        step.forward = command.clone();
        self.apply(inverse);
        self.apply(command);
        self.redo.clear();
        true
    }

    /// Undoes the running preview. Returns whether there was one.
    pub fn cancel(&mut self) -> bool {
        let Some(inverse) = self.preview.take() else {
            return false;
        };
        self.apply(inverse);
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Every recorded command in the order it was first made, each with
    /// whether it is done; the undone ones come last and can be redone.
    pub fn history(&self) -> impl Iterator<Item = (&Command, bool)> {
        let done = self.undo.iter().map(|step| (&step.forward, true));
        done.chain(self.redo.iter().rev().map(|step| (&step.forward, false)))
    }

    /// Returns whether there was a step to undo.
    pub fn undo(&mut self) -> bool {
        self.cancel();
        let Some(step) = self.undo.pop() else {
            return false;
        };
        self.apply(step.inverse.clone());
        self.redo.push(step);
        true
    }

    /// Returns whether there was a step to redo.
    pub fn redo(&mut self) -> bool {
        self.cancel();
        let Some(step) = self.redo.pop() else {
            return false;
        };
        self.apply(step.forward.clone());
        self.undo.push(step);
        true
    }

    fn find(&self, id: BodyId) -> Result<usize, usize> {
        self.bodies.binary_search_by_key(&id, |body| body.id)
    }

    /// Ids that are not in the document are skipped, and left out of the inverse.
    fn apply(&mut self, command: Command) -> Command {
        match command {
            Command::AddBodies(bodies) => {
                let mut added = Vec::with_capacity(bodies.len());
                for body in bodies {
                    if let Err(i) = self.find(body.id) {
                        self.next_id = self.next_id.max(body.id.0 + 1);
                        self.bodies.insert(i, body);
                        added.push(body.id);
                    }
                }
                Command::RemoveBodies(added)
            }
            Command::RemoveBodies(ids) => {
                let removed = ids
                    .iter()
                    .filter_map(|&id| self.find(id).ok().map(|i| self.bodies.remove(i)))
                    .collect();
                Command::AddBodies(removed)
            }
            Command::SetTransforms(moves) => {
                let old = moves
                    .into_iter()
                    .filter_map(|(id, transform)| {
                        let i = self.find(id).ok()?;
                        let old = std::mem::replace(&mut self.bodies[i].transform, transform);
                        Some((id, old))
                    })
                    .collect();
                Command::SetTransforms(old)
            }
            Command::SetShape(id, shape) => match self.find(id) {
                Ok(i) => Command::SetShape(id, std::mem::replace(&mut self.bodies[i].shape, shape)),
                Err(_) => Command::SetShape(id, shape),
            },
        }
    }
}

/// Whether applying `command` left the document as it was, given the inverse
/// it returned.
fn unchanged(command: &Command, inverse: &Command) -> bool {
    command == inverse
        || match inverse {
            Command::AddBodies(bodies) => bodies.is_empty(),
            Command::RemoveBodies(ids) => ids.is_empty(),
            Command::SetTransforms(moves) => moves.is_empty(),
            Command::SetShape(..) => false,
        }
}

/// A document with one box of edge 2 on the origin, not an undo step.
impl Default for Document {
    fn default() -> Self {
        let mut doc = Self::empty();
        let size = Vec3::ONE * 2.0;
        let body = doc.new_body(Shape::Box { size }, Transform::IDENTITY);
        doc.apply(Command::AddBodies(vec![body]));
        doc
    }
}

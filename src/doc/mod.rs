//! The document: what the user builds. It changes only through [`Command`]s,
//! and every committed command is one undo step.

mod derived;
mod hole;
mod selection;
mod source;
mod transform;

pub use derived::Derived;
pub use hole::Hole;
pub use source::{FaceName, Import, Source};
pub use selection::{PickMode, Selected, Selection, select_all};
pub use transform::{Space, TransformValue, transformed};

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

pub use crate::kernel::boolean::Op;
use crate::kernel::import::Report;
use crate::kernel::{DEFAULT_TOLERANCE, Mesh, Shape};
use crate::math::{Transform, Vec3, bounding_sphere};

/// Names a body for the document's whole life: an id is never given out twice,
/// not even after its body was removed and the removal undone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BodyId(pub u64);

#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    pub id: BodyId,
    pub recipe: Recipe,
}

impl Body {
    pub fn solid(&self) -> Option<&Solid> {
        match &self.recipe {
            Recipe::Solid(solid) => Some(solid),
            Recipe::Boolean { .. } => None,
        }
    }

    /// Its source's name, or its op's.
    pub fn name(&self) -> &str {
        match &self.recipe {
            Recipe::Solid(solid) => solid.source.name(),
            Recipe::Boolean { op, .. } => op_name(*op),
        }
    }
}

/// How a body's geometry is made.
#[derive(Clone, Debug, PartialEq)]
pub enum Recipe {
    Solid(Solid),
    /// `op` of two other bodies, which only this one uses: they are not
    /// drawn on their own. It has no transform: moving it moves its solids.
    /// Its faces are the first operand's, then the second's.
    Boolean { op: Op, operands: [BodyId; 2] },
}

/// A shape or an import, placed by its own transform.
#[derive(Clone, Debug, PartialEq)]
pub struct Solid {
    pub source: Source,
    pub transform: Transform,
}

impl Solid {
    /// A sphere around it: its source's, placed and scaled.
    pub fn bounding_sphere(&self) -> (Vec3, f64) {
        let s = self.transform.scale;
        let scale = s.x.abs().max(s.y.abs()).max(s.z.abs());
        let (center, radius) = self.source.bounds();
        (self.transform.matrix().transform_point(center), radius * scale)
    }
}

/// The name of a boolean in the history and the panels.
pub fn op_name(op: Op) -> &'static str {
    match op {
        Op::Union => "Union",
        Op::Difference => "Difference",
        Op::Intersection => "Intersection",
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
            Command::AddBodies(bodies) => match &bodies[..] {
                [Body { recipe: Recipe::Solid(solid), .. }] => match &solid.source {
                    Source::Shape(shape) => write!(f, "Add {}", shape.name()),
                    Source::Import(import) => write!(f, "Import {}", import.name),
                },
                [Body { recipe: Recipe::Boolean { op, .. }, .. }] => write!(f, "{}", op_name(*op)),
                [
                    Body { id: tool, recipe: Recipe::Solid(_) },
                    Body { recipe: Recipe::Boolean { op: Op::Difference, operands: [_, operand] }, .. },
                ] if operand == tool => write!(f, "Hole"),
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
    /// Each operand's boolean.
    owners: HashMap<BodyId, BodyId>,
    next_id: u64,
    /// How far a curved surface's mesh may lie from it, in model units.
    tolerance: f64,
    undo: Vec<Step>,
    redo: Vec<Step>,
    next_step: u64,
    /// Where the history was when the document was last saved or opened.
    saved: Mark,
    /// The inverse of the first preview since the last commit or cancel: it
    /// restores the state from before the preview began. Previews between two
    /// commits change the same values, so later inverses are not needed.
    preview: Option<Command>,
}

#[derive(Clone)]
struct Step {
    forward: Command,
    inverse: Command,
    /// Unique in the document: what a [`Mark`] knows the step by.
    serial: u64,
}

/// A place in the history: how many steps are done, and the last of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    depth: usize,
    last: Option<u64>,
}

fn mark_of(steps: &[Step]) -> Mark {
    Mark {
        depth: steps.len(),
        last: steps.last().map(|step| step.serial),
    }
}

impl Document {
    /// A document without bodies.
    pub fn empty() -> Self {
        Self::with_tolerance(DEFAULT_TOLERANCE)
    }

    /// A document without bodies whose curved surfaces are meshed at
    /// `tolerance`.
    pub fn with_tolerance(tolerance: f64) -> Self {
        Self {
            bodies: Vec::new(),
            owners: HashMap::new(),
            next_id: 0,
            tolerance,
            undo: Vec::new(),
            redo: Vec::new(),
            next_step: 0,
            saved: Mark { depth: 0, last: None },
            preview: None,
        }
    }

    /// The chord tolerance of curved surfaces' meshes (`Shape::mesh`).
    pub fn tolerance(&self) -> f64 {
        self.tolerance
    }

    pub fn bodies(&self) -> &[Body] {
        &self.bodies
    }

    pub fn body(&self, id: BodyId) -> Option<&Body> {
        self.find(id).ok().map(|i| &self.bodies[i])
    }

    pub fn solid(&self, id: BodyId) -> Option<&Solid> {
        self.body(id)?.solid()
    }

    /// The bodies no boolean uses: those drawn and picked.
    pub fn tops(&self) -> impl Iterator<Item = &Body> {
        self.bodies.iter().filter(|body| !self.owners.contains_key(&body.id))
    }

    /// The top body that `id` is part of, `id` itself if it is one.
    pub fn top(&self, mut id: BodyId) -> BodyId {
        while let Some(&owner) = self.owners.get(&id) {
            id = owner;
        }
        id
    }

    /// The solids a body is made of, in the order of its faces.
    pub fn solids(&self, id: BodyId) -> Vec<BodyId> {
        let mut solids = Vec::new();
        self.walk(id, &mut |body| {
            if body.solid().is_some() {
                solids.push(body.id);
            }
        });
        solids
    }

    /// `id` and every body it is made of, operands after their boolean.
    pub fn parts(&self, id: BodyId) -> Vec<BodyId> {
        let mut parts = Vec::new();
        self.walk(id, &mut |body| parts.push(body.id));
        parts
    }

    fn walk(&self, id: BodyId, visit: &mut impl FnMut(&Body)) {
        let Some(body) = self.body(id) else {
            return;
        };
        visit(body);
        if let Recipe::Boolean { operands, .. } = body.recipe {
            for operand in operands {
                self.walk(operand, visit);
            }
        }
    }

    /// How many faces the body has: its shape's, or its operands' together.
    pub fn face_count(&self, id: BodyId) -> u32 {
        self.solids(id)
            .iter()
            .filter_map(|&solid| self.solid(solid))
            .map(|solid| solid.source.element_counts()[0])
            .sum()
    }

    /// The solid that face `face` of body `id` comes from, and its index there.
    pub fn face_source(&self, id: BodyId, face: u32) -> Option<(BodyId, u32)> {
        let mut first = 0;
        for solid in self.solids(id) {
            let count = self.solid(solid)?.source.element_counts()[0];
            if face < first + count {
                return Some((solid, face - first));
            }
            first += count;
        }
        None
    }

    /// Whether solid `solid` is subtracted in body `id`: the second operand
    /// of an odd number of differences on its way up to `id`. Its faces
    /// then face the other way in `id`'s result.
    pub fn subtracted(&self, id: BodyId, solid: BodyId) -> bool {
        match self.body(id).map(|body| &body.recipe) {
            Some(&Recipe::Boolean { op, operands: [a, b] }) => match self.parts(a).contains(&solid) {
                true => self.subtracted(a, solid),
                false => (op == Op::Difference) != self.subtracted(b, solid),
            },
            _ => false,
        }
    }

    /// A sphere around a body: around its solids, for a boolean.
    pub fn bounding_sphere(&self, id: BodyId) -> Option<(Vec3, f64)> {
        let solids = self.solids(id);
        bounding_sphere(solids.iter().filter_map(|&s| self.solid(s)).map(Solid::bounding_sphere))
    }

    /// A sphere around every body. `None` without bodies.
    pub fn bounds(&self) -> Option<(Vec3, f64)> {
        let solids = self.bodies.iter().filter_map(Body::solid);
        bounding_sphere(solids.map(Solid::bounding_sphere))
    }

    /// A body with a fresh id, not yet in the document: add it with
    /// [`Command::AddBodies`].
    pub fn new_body(&mut self, recipe: Recipe) -> Body {
        Body {
            id: self.new_id(),
            recipe,
        }
    }

    fn new_id(&mut self) -> BodyId {
        self.next_id += 1;
        BodyId(self.next_id - 1)
    }

    /// A primitive with a fresh id, not yet in the document.
    pub fn new_solid(&mut self, shape: Shape, transform: Transform) -> Body {
        let source = Source::Shape(shape);
        self.new_body(Recipe::Solid(Solid { source, transform }))
    }

    /// A body of a mesh read from file `name`, not yet in the document.
    pub fn new_import(&mut self, name: String, mesh: Mesh, report: Report) -> Body {
        let source = self.import_source(name, mesh, report);
        let transform = Transform::IDENTITY;
        self.new_body(Recipe::Solid(Solid { source, transform }))
    }

    /// A mesh read from file `name` as a source, which solids share.
    pub fn import_source(&mut self, name: String, mesh: Mesh, report: Report) -> Source {
        Source::Import(Arc::new(Import::new(name, mesh, report)))
    }

    /// Fills an empty document with `bodies` as they were saved, ids
    /// included, without history. Fails, saying why, unless they are trees:
    /// unique ids, and each boolean's operands other bodies that no other
    /// boolean uses, every body reached from a top body.
    pub fn restore_bodies(&mut self, mut bodies: Vec<Body>) -> Result<(), &'static str> {
        assert!(self.bodies.is_empty(), "bodies are restored into an empty document");
        bodies.sort_by_key(|body| body.id);
        if bodies.windows(2).any(|pair| pair[0].id == pair[1].id) {
            return Err("two bodies have the same id");
        }
        let exists = |id: BodyId| bodies.binary_search_by_key(&id, |body| body.id).is_ok();
        let mut owners = HashMap::new();
        for body in &bodies {
            if let Recipe::Boolean { operands, .. } = body.recipe {
                for operand in operands {
                    if operand == body.id || !exists(operand) || owners.insert(operand, body.id).is_some() {
                        return Err("a boolean's operands are not bodies of its own");
                    }
                }
            }
        }
        // Bodies in a cycle all have an owner, so no top body reaches them.
        let mut stack: Vec<BodyId> = bodies.iter().map(|body| body.id).filter(|id| !owners.contains_key(id)).collect();
        let mut reached = 0;
        while let Some(id) = stack.pop() {
            reached += 1;
            let i = bodies.binary_search_by_key(&id, |body| body.id).unwrap();
            if let Recipe::Boolean { operands, .. } = bodies[i].recipe {
                stack.extend(operands);
            }
        }
        if reached != bodies.len() {
            return Err("booleans use each other in a cycle");
        }
        let next_id = bodies.last().map_or(Some(0), |body| body.id.0.checked_add(1));
        self.next_id = next_id.ok_or("a body id is too large")?;
        self.bodies = bodies;
        self.owners = owners;
        Ok(())
    }

    /// A boolean of two different top bodies, not yet in the document;
    /// `None` too when a solid of either does not bound a solid (`Source::solid`).
    pub fn combine(&mut self, op: Op, operands: [BodyId; 2]) -> Option<Body> {
        if operands[0] == operands[1] || !operands.iter().all(|&id| self.operand(id)) {
            return None;
        }
        Some(self.new_body(Recipe::Boolean { op, operands }))
    }

    /// `hole` in top body `target`: its cylinder and the difference, with
    /// fresh ids, not yet in the document; `None` when `target` cannot be
    /// an operand (as for [`Document::combine`]).
    pub fn new_hole(&mut self, target: BodyId, hole: &Hole) -> Option<Vec<Body>> {
        if !self.operand(target) {
            return None;
        }
        let ids = [self.new_id(), self.new_id()];
        Some(hole.bodies(target, ids))
    }

    /// Whether `id` is a top body whose solids all bound a solid.
    fn operand(&self, id: BodyId) -> bool {
        let top = self.body(id).is_some() && !self.owners.contains_key(&id);
        top && self.solids(id).into_iter().filter_map(|id| self.solid(id)).all(|solid| solid.source.solid())
    }

    /// Removes the top bodies of `ids` with everything they are made of.
    pub fn removal(&self, ids: &[BodyId]) -> Command {
        let mut removed: Vec<BodyId> = ids.iter().flat_map(|&id| self.parts(self.top(id))).collect();
        removed.sort_unstable();
        removed.dedup();
        Command::RemoveBodies(removed)
    }

    /// Copies of the top bodies of `ids` with everything they are made of,
    /// with fresh ids, not yet in the document; and each top's copy.
    pub fn copies(&mut self, ids: &[BodyId]) -> (Vec<Body>, HashMap<BodyId, BodyId>) {
        let mut tops: Vec<BodyId> = ids.iter().map(|&id| self.top(id)).collect();
        tops.sort_unstable();
        tops.dedup();
        let mut copies = Vec::new();
        let mut of = HashMap::new();
        for top in tops {
            let copy = self.copy(top, &mut copies);
            of.insert(top, copy);
        }
        (copies, of)
    }

    fn copy(&mut self, id: BodyId, copies: &mut Vec<Body>) -> BodyId {
        let recipe = match self.body(id).expect("a body to copy").recipe.clone() {
            Recipe::Boolean { op, operands } => Recipe::Boolean {
                op,
                operands: operands.map(|operand| self.copy(operand, copies)),
            },
            solid => solid,
        };
        let body = self.new_body(recipe);
        let id = body.id;
        copies.push(body);
        id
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
            serial: self.next_step,
        });
        self.next_step += 1;
        self.redo.clear();
        true
    }

    /// Where the history is now.
    pub fn mark(&self) -> Mark {
        mark_of(&self.undo)
    }

    /// The document was saved as it was at `mark`.
    pub fn saved_at(&mut self, mark: Mark) {
        self.saved = mark;
    }

    /// Whether the history has moved since the document was last saved or
    /// opened; undoing back there makes it unmodified again.
    pub fn modified(&self) -> bool {
        self.saved != self.mark()
    }

    /// Where the history was before its last step.
    pub fn mark_before_last(&self) -> Mark {
        mark_of(&self.undo[..self.undo.len().saturating_sub(1)])
    }

    /// Undoes or redoes steps until the history is at `mark`, after
    /// cancelling a running preview. Returns false, and changes nothing but
    /// the preview, when `mark` is no longer in the history.
    pub fn restore(&mut self, mark: Mark) -> bool {
        self.cancel();
        let behind = self.undo.len().checked_sub(mark.depth).filter(|_| mark_of(&self.undo[..mark.depth]) == mark);
        // The steps redo brings back come from the end of the redo stack.
        let ahead = mark.depth.checked_sub(self.undo.len()).filter(|&n| {
            n > 0 && n <= self.redo.len() && Some(self.redo[self.redo.len() - n].serial) == mark.last
        });
        match (behind, ahead) {
            (Some(n), _) => (0..n).for_each(|_| _ = self.undo()),
            (None, Some(n)) => (0..n).for_each(|_| _ = self.redo()),
            (None, None) => return false,
        }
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
        // A changed step is another place in the history.
        step.serial = self.next_step;
        self.next_step += 1;
        self.apply(inverse);
        self.apply(command);
        self.redo.clear();
        true
    }

    /// Whether a preview runs: a change not yet committed or cancelled.
    pub fn previewing(&self) -> bool {
        self.preview.is_some()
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
                        if let Recipe::Boolean { operands, .. } = body.recipe {
                            self.owners.extend(operands.map(|operand| (operand, body.id)));
                        }
                        added.push(body.id);
                        self.bodies.insert(i, body);
                    }
                }
                Command::RemoveBodies(added)
            }
            Command::RemoveBodies(ids) => {
                let removed: Vec<Body> = ids
                    .iter()
                    .filter_map(|&id| self.find(id).ok().map(|i| self.bodies.remove(i)))
                    .collect();
                for body in &removed {
                    if let Recipe::Boolean { operands, .. } = body.recipe {
                        for operand in operands {
                            self.owners.remove(&operand);
                        }
                    }
                }
                Command::AddBodies(removed)
            }
            Command::SetTransforms(moves) => {
                let old = moves
                    .into_iter()
                    .filter_map(|(id, transform)| {
                        let i = self.find(id).ok()?;
                        let Recipe::Solid(solid) = &mut self.bodies[i].recipe else {
                            return None;
                        };
                        Some((id, std::mem::replace(&mut solid.transform, transform)))
                    })
                    .collect();
                Command::SetTransforms(old)
            }
            Command::SetShape(id, shape) => {
                let solid = self.find(id).ok().and_then(|i| match &mut self.bodies[i].recipe {
                    Recipe::Solid(solid) => Some(solid),
                    Recipe::Boolean { .. } => None,
                });
                match solid.map(|solid| &mut solid.source) {
                    Some(Source::Shape(old)) => Command::SetShape(id, std::mem::replace(old, shape)),
                    _ => Command::SetShape(id, shape),
                }
            }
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
        let body = doc.new_solid(Shape::Box { size }, Transform::IDENTITY);
        doc.apply(Command::AddBodies(vec![body]));
        doc
    }
}

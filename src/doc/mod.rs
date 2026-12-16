//! The document: what the user builds, a list of features. It changes only
//! through [`Command`]s, and every committed command is one undo step. The
//! bodies are what evaluating the features gives.

mod derived;
mod evaluate;
mod feature;
mod hole;
mod reference;
mod selection;
mod source;
mod transform;

pub use derived::Derived;
pub use evaluate::{FeatureError, SketchRegion};
pub use feature::{Combine, Extrude, FaceKey, FaceRef, Feature, FeatureId, FeatureKind, Revolve, OriginPlane, SketchFeature, SketchPlane, list_names};
pub use hole::Hole;
pub use reference::ModelRef;
pub use source::{FaceName, Import, Source};
pub use selection::{PickMode, Selected, Selection, select_all};
pub use transform::{Space, TransformValue, transformed};

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use evaluate::{Cache, Evaluation};
pub use crate::kernel::boolean::Op;
use crate::kernel::import::Report;
use crate::kernel::{DEFAULT_TOLERANCE, Mesh, Shape};
use crate::math::{self, Transform, Vec3, bounding_sphere};
use crate::sketch::{Reference, Sketch};

/// Half the origin planes' least side, mm.
const ORIGIN_PLANE_HALF: f64 = 50.0;

/// Names a body: a top body, or one a boolean used up, by the feature that
/// made it; the nodes features add over it by ids of their own.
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

/// A sphere around body `id`, its nodes found by `body`: a solid's, a
/// union's around both operands, a difference's its target's (what it takes
/// away never reaches past it), an intersection's the smaller operand's.
fn body_sphere<'a>(body: &dyn Fn(BodyId) -> Option<&'a Body>, id: BodyId) -> Option<(Vec3, f64)> {
    match &body(id)?.recipe {
        Recipe::Solid(solid) => Some(solid.bounding_sphere()),
        &Recipe::Boolean { op, operands: [a, b] } => {
            let (a, b) = (body_sphere(body, a)?, body_sphere(body, b)?);
            match op {
                Op::Union => bounding_sphere([a, b].into_iter()),
                Op::Difference => Some(a),
                Op::Intersection => Some(if b.1 < a.1 { b } else { a }),
            }
        }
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
    /// Features with ids from [`Document::new_feature`], each at its index
    /// in the list after the insertion, ascending.
    AddFeatures(Vec<(usize, Feature)>),
    RemoveFeatures(Vec<FeatureId>),
    /// Features replaced by others with their ids.
    SetFeatures(Vec<Feature>),
    /// The placements of solids and of sketches on their own frames.
    SetTransforms(Vec<(FeatureId, Transform)>),
    /// How many features are evaluated; those after are rolled back.
    #[cfg_attr(not(test), expect(dead_code, reason = "the feature list (M3 step 7) moves the marker"))]
    SetRollback(usize),
}

/// The name of a command in the history.
impl fmt::Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let count = |f: &mut fmt::Formatter, verb: &str, noun: &str, n: usize| match n {
            1 => write!(f, "{verb} {noun}"),
            n => write!(f, "{verb} {n} {noun}s"),
        };
        match self {
            Command::AddFeatures(features) => match &features[..] {
                [(_, feature)] => write!(f, "{}", feature.name()),
                _ => count(f, "Add", "feature", features.len()),
            },
            Command::RemoveFeatures(ids) => count(f, "Delete", "feature", ids.len()),
            Command::SetFeatures(features) => match &features[..] {
                [Feature { kind: FeatureKind::Solid(solid), .. }] => write!(f, "Change {}", solid.source.name()),
                [feature] => write!(f, "Change {}", feature.name()),
                _ => count(f, "Change", "feature", features.len()),
            },
            Command::SetTransforms(moves) => count(f, "Transform", "body", moves.len()),
            Command::SetRollback(_) => write!(f, "Roll back"),
        }
    }
}

pub struct Document {
    /// In the order they are evaluated.
    features: Vec<Feature>,
    /// How many of them are evaluated.
    rollback: usize,
    /// The bodies they make, and their errors.
    evaluation: Evaluation,
    cache: Cache,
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
    /// A document without features whose curved surfaces are meshed at
    /// `tolerance`.
    pub fn with_tolerance(tolerance: f64) -> Self {
        Self {
            features: Vec::new(),
            rollback: 0,
            evaluation: Evaluation::default(),
            cache: Cache::default(),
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

    /// In the order they are evaluated.
    pub fn features(&self) -> &[Feature] {
        &self.features
    }

    pub fn feature(&self, id: FeatureId) -> Option<&Feature> {
        self.features.iter().find(|f| f.id == id)
    }

    /// How many features are evaluated; those after are rolled back.
    pub fn rollback(&self) -> usize {
        self.rollback
    }

    /// An extrude's extent along its sketch's normal as evaluated: a
    /// through one's as far as its target made it.
    pub fn extent(&self, extrude: FeatureId) -> Option<(f64, f64)> {
        self.evaluation.extents.get(&extrude).copied()
    }

    /// The features that could not be evaluated, and why.
    pub fn errors(&self) -> &[(FeatureId, FeatureError)] {
        &self.evaluation.errors
    }

    /// Where a sketch lies, as evaluated.
    pub fn frame(&self, sketch: FeatureId) -> Option<Transform> {
        self.evaluation.frames.get(&sketch).copied()
    }

    /// A sketch as evaluated: solved again where its references moved.
    pub fn sketch(&self, id: FeatureId) -> Option<&Sketch> {
        match &self.feature(id)?.kind {
            FeatureKind::Sketch(feature) => Some(self.evaluation.sketches.get(&id).unwrap_or(&feature.sketch)),
            _ => None,
        }
    }

    /// A sketch's closed regions as evaluated; none for a feature that is
    /// no sketch or was not evaluated.
    pub fn regions(&self, id: FeatureId) -> &[SketchRegion] {
        let Some(regions) = self.evaluation.regions.get(&id) else { return &[] };
        regions.get_or_init(|| {
            let Some(sketch) = self.sketch(id) else { return Vec::new() };
            (sketch.profiles().iter())
                .map(|region| SketchRegion { name: region.name(), filled: region.filled(self.tolerance) })
                .collect()
        })
    }

    /// The nearest sheet the ray from `origin` along `along` passes through
    /// in front of `hit`, with how far along it: a sketch region, or an
    /// origin plane. A sheet whose plane holds the hit point is in front of
    /// it, because the ray's distance to the hit can be off by a face's slope
    /// across a pixel. A region wins over the plane it lies on. Where a region
    /// or `hit` is behind it, a plane counts only where `near_outline` says
    /// the ray passes near its outline, so a plane never hides what lies
    /// behind it.
    pub fn sheet_at(
        &self,
        origin: Vec3,
        along: Vec3,
        hit: Option<RayHit>,
        near_outline: impl Fn(&PlaneHit) -> bool,
    ) -> Option<(f64, Selected)> {
        let slack = self.tolerance / along.length();
        let in_front = |distance: f64, frame: Transform| {
            hit.is_none_or(|hit| {
                let off = (hit.point - frame.translation).dot(frame.rotation.rotate(Vec3::Z)).abs();
                distance <= hit.distance + slack || off <= self.tolerance + hit.precision
            })
        };
        let region = self.region_at(origin, along, in_front);
        let anywhere = region.is_none() && hit.is_none();
        let plane = (self.origin_planes_at(origin, along).into_iter())
            .filter(|plane| in_front(plane.distance, plane.plane.frame()) && (anywhere || near_outline(plane)))
            .min_by(|a, b| a.distance.total_cmp(&b.distance));
        match (region, plane) {
            (Some((distance, _)), Some(plane)) if plane.distance + slack < distance => {
                Some((plane.distance, Selected::Plane(plane.plane)))
            }
            (Some(region), _) => Some(region),
            (None, plane) => plane.map(|plane| (plane.distance, Selected::Plane(plane.plane))),
        }
    }

    /// The nearest sketch region the ray from `origin` along `along` passes
    /// through where `keep` takes its distance and its sketch's frame, with
    /// how far along it.
    fn region_at(&self, origin: Vec3, along: Vec3, keep: impl Fn(f64, Transform) -> bool) -> Option<(f64, Selected)> {
        let mut nearest: Option<(f64, Selected)> = None;
        for feature in self.features.iter().filter(|f| self.evaluation.regions.contains_key(&f.id)) {
            let Some(frame) = self.frame(feature.id) else { continue };
            let Some((distance, point)) = ray_meets(origin, along, frame).filter(|&(d, _)| keep(d, frame)) else {
                continue;
            };
            if nearest.as_ref().is_some_and(|(d, _)| *d <= distance) {
                continue;
            }
            let point = [point.x, point.y];
            if let Some(region) = self.regions(feature.id).iter().find(|r| r.filled.contains(point)) {
                nearest = Some((distance, Selected::Region(feature.id, region.name.clone())));
            }
        }
        nearest
    }

    /// The origin planes whose squares the ray from `origin` along `along`
    /// passes through.
    pub fn origin_planes_at(&self, origin: Vec3, along: Vec3) -> Vec<PlaneHit> {
        let half = self.origin_plane_half();
        (OriginPlane::ALL.into_iter())
            .filter_map(|plane| {
                let frame = plane.frame();
                let (distance, local) = ray_meets(origin, along, frame)?;
                let [x, y] = [local.x, local.y];
                if x.abs() > half || y.abs() > half {
                    return None;
                }
                let outline = [Vec3::new(half.copysign(x), y, 0.0), Vec3::new(x, half.copysign(y), 0.0)];
                Some(PlaneHit {
                    plane,
                    distance,
                    point: origin + along * distance,
                    outline: outline.map(|p| frame.matrix().transform_point(p)),
                })
            })
            .collect()
    }

    /// What the whole view frames: every body, else the origin planes.
    pub fn framed(&self) -> (Vec3, f64) {
        self.bounds().unwrap_or_else(|| self.origin_plane_bounds())
    }

    /// A sphere around the origin planes.
    pub fn origin_plane_bounds(&self) -> (Vec3, f64) {
        (Vec3::ZERO, self.origin_plane_half() * std::f64::consts::SQRT_2)
    }

    /// Half the side of the origin planes' squares: `ORIGIN_PLANE_HALF`, or
    /// as far as the bodies reach from the origin.
    pub fn origin_plane_half(&self) -> f64 {
        let reach = self.bounds().map_or(0.0, |(center, radius)| center.length() + radius);
        reach.max(ORIGIN_PLANE_HALF)
    }

    /// `model` placed in the sketch on `frame` as the model is now, nearest
    /// `near`, of its kind; `None` where it is not.
    pub fn place_reference(&self, model: &ModelRef, frame: Transform, near: Reference) -> Option<Reference> {
        reference::place(model, frame, near, |face| {
            reference::face_surface(self.solid(self.face_solid(face)?)?, face.face, self.tolerance)
        })
    }

    /// The top body face `face` lies on, as evaluated.
    pub fn face_body(&self, face: &FaceRef) -> Option<BodyId> {
        self.face_solid(face).map(|solid| self.top(solid))
    }

    /// The solid face `face` comes from, as evaluated.
    fn face_solid(&self, face: &FaceRef) -> Option<BodyId> {
        let (&solid, _) = self.evaluation.solids.iter().find(|(_, made)| **made == (face.feature, face.solid))?;
        Some(solid)
    }

    /// The bodies the features make: the top bodies and what they are made
    /// of, sorted by id.
    pub fn bodies(&self) -> &[Body] {
        &self.evaluation.bodies
    }

    pub fn body(&self, id: BodyId) -> Option<&Body> {
        self.find(id).ok().map(|i| &self.evaluation.bodies[i])
    }

    pub fn solid(&self, id: BodyId) -> Option<&Solid> {
        self.body(id)?.solid()
    }

    /// The bodies no boolean uses: those drawn and picked.
    pub fn tops(&self) -> impl Iterator<Item = &Body> {
        self.evaluation.bodies.iter().filter(|body| !self.evaluation.owners.contains_key(&body.id))
    }

    /// The top body that `id` is part of, `id` itself if it is one.
    pub fn top(&self, mut id: BodyId) -> BodyId {
        while let Some(&owner) = self.evaluation.owners.get(&id) {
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

    /// A sphere around a body (`body_sphere`).
    pub fn bounding_sphere(&self, id: BodyId) -> Option<(Vec3, f64)> {
        body_sphere(&|id| self.body(id), id)
    }

    /// A sphere around every top body. `None` without bodies.
    pub fn bounds(&self) -> Option<(Vec3, f64)> {
        let spheres: Vec<(Vec3, f64)> = self.tops().filter_map(|body| self.bounding_sphere(body.id)).collect();
        bounding_sphere(spheres.into_iter())
    }

    /// A feature with a fresh id, not yet in the document: add it with
    /// [`Document::adding`].
    pub fn new_feature(&mut self, kind: FeatureKind) -> Feature {
        Feature { id: self.new_feature_id(), kind }
    }

    /// The command that adds `features` in order where the rollback marker
    /// stands.
    pub fn adding(&self, features: Vec<Feature>) -> Command {
        Command::AddFeatures(features.into_iter().enumerate().map(|(k, f)| (self.rollback + k, f)).collect())
    }

    /// A new body of `shape`, placed by `transform`, not yet in the document.
    pub fn new_solid(&mut self, shape: Shape, transform: Transform) -> Feature {
        self.new_feature(FeatureKind::Solid(Solid { source: Source::Shape(shape), transform }))
    }

    /// A new body of a mesh read from file `name`, not yet in the document.
    pub fn new_import(&mut self, name: String, mesh: Mesh, report: Report) -> Feature {
        let source = self.import_source(name, mesh, report);
        self.new_feature(FeatureKind::Solid(Solid { source, transform: Transform::IDENTITY }))
    }

    /// A mesh read from file `name` as a source, which solids share.
    pub fn import_source(&mut self, name: String, mesh: Mesh, report: Report) -> Source {
        Source::Import(Arc::new(Import::new(name, mesh, report)))
    }

    /// Fills an empty document with `features` as they were saved, ids
    /// included, without history, the first `rollback` of them evaluated.
    /// Fails, saying why, when two have one id.
    pub fn restore_features(&mut self, features: Vec<Feature>, rollback: usize) -> Result<(), &'static str> {
        assert!(self.features.is_empty(), "features are restored into an empty document");
        let mut ids: Vec<FeatureId> = features.iter().map(|f| f.id).collect();
        ids.sort_unstable();
        if ids.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err("two features have the same id");
        }
        if rollback > features.len() {
            return Err("the rollback marker is past the features");
        }
        if ids.last().is_some_and(|id| id.0 >= evaluate::FEATURE_IDS) {
            return Err("a feature id is too large");
        }
        let references = |feature: &Feature| match &feature.kind {
            FeatureKind::Sketch(sketch) => sketch.references.keys().all(|&id| sketch.sketch.is_reference(id)),
            _ => true,
        };
        if !features.iter().all(references) {
            return Err("a sketch's model reference is not a reference of it");
        }
        self.next_id = ids.last().map_or(0, |id| id.0 + 1);
        self.features = features;
        self.rollback = rollback;
        self.evaluate();
        Ok(())
    }

    /// A boolean of two different top bodies, not yet in the document;
    /// `None` too when a solid of either does not bound a solid (`Source::solid`).
    pub fn combine(&mut self, op: Op, [target, tool]: [BodyId; 2]) -> Option<Feature> {
        if target == tool || !self.operand(target) || !self.operand(tool) {
            return None;
        }
        Some(self.new_feature(FeatureKind::Boolean { op, target, tool }))
    }

    /// `hole` in top body `target`, not yet in the document; `None` when
    /// `target` cannot be an operand (as for [`Document::combine`]).
    pub fn new_hole(&mut self, target: BodyId, hole: Hole) -> Option<Feature> {
        self.operand(target).then(|| self.new_feature(FeatureKind::Hole { target, hole }))
    }

    /// Whether `id` is a top body whose solids all bound a solid.
    fn operand(&self, id: BodyId) -> bool {
        let top = self.body(id).is_some() && !self.evaluation.owners.contains_key(&id);
        top && self.solids(id).into_iter().filter_map(|id| self.solid(id)).all(|solid| solid.source.solid())
    }

    /// The features that make the top bodies of `ids`, in the list's order.
    fn makers(&self, ids: &[BodyId]) -> Vec<FeatureId> {
        let mut makers: Vec<FeatureId> =
            ids.iter().filter_map(|&id| self.evaluation.makers.get(&self.top(id))).flatten().copied().collect();
        makers.sort_by_key(|&id| self.position(id));
        makers.dedup();
        makers
    }

    fn position(&self, id: FeatureId) -> Option<usize> {
        self.features.iter().position(|f| f.id == id)
    }

    /// Removes the top bodies of `ids`: the features that make them.
    /// Sketches stay.
    pub fn removal(&self, ids: &[BodyId]) -> Command {
        Command::RemoveFeatures(self.makers(ids))
    }

    /// Copies of the features that make the top bodies of `ids`, and of the
    /// sketches they sweep, with fresh ids and their references among them
    /// mapped, not yet in the document; and each top's copy.
    pub fn copies(&mut self, ids: &[BodyId]) -> (Vec<Feature>, HashMap<BodyId, BodyId>) {
        let mut copied = self.makers(ids);
        let sketches: Vec<FeatureId> = (copied.iter())
            .filter_map(|&id| self.feature(id))
            .flat_map(|f| f.references().0)
            .filter(|&id| matches!(self.feature(id).map(|f| &f.kind), Some(FeatureKind::Sketch(_))))
            .collect();
        copied.extend(sketches);
        copied.sort_by_key(|&id| self.position(id));
        copied.dedup();
        let fresh: HashMap<FeatureId, FeatureId> = (copied.iter()).map(|&id| (id, self.new_feature_id())).collect();
        let feature = |id: FeatureId| fresh.get(&id).copied().unwrap_or(id);
        let body = |id: BodyId| fresh.get(&FeatureId(id.0)).map_or(id, |f| f.body());
        let copies = (copied.iter())
            .filter_map(|&id| self.feature(id))
            .map(|f| Feature { id: fresh[&f.id], kind: f.mapped(feature, body) })
            .collect();
        let tops = ids.iter().map(|&id| self.top(id)).map(|top| (top, body(top))).collect();
        (copies, tops)
    }

    /// An id no feature had or will have: given out once.
    pub fn new_feature_id(&mut self) -> FeatureId {
        self.next_id += 1;
        FeatureId(self.next_id - 1)
    }

    /// The feature that places a solid, and its placement: the solid's own
    /// feature, or the sketch a sweep comes from while it lies on its own
    /// frame. `None` for a hole's cylinder and a sweep of a sketch on a face.
    pub fn placement(&self, solid: BodyId) -> Option<(FeatureId, Transform)> {
        let &(feature, _) = self.evaluation.solids.get(&solid)?;
        match &self.feature(feature)?.kind {
            FeatureKind::Solid(solid) => Some((feature, solid.transform)),
            FeatureKind::Extrude(Extrude { sketch, .. }) | FeatureKind::Revolve(Revolve { sketch, .. }) => {
                match &self.feature(*sketch)?.kind {
                    FeatureKind::Sketch(SketchFeature { plane: SketchPlane::Placed(frame), .. }) => Some((*sketch, *frame)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The stable name of face `face` of body `id`.
    pub fn face_ref(&self, id: BodyId, face: u32) -> Option<FaceRef> {
        let (solid, index) = self.face_source(id, face)?;
        let &(feature, k) = self.evaluation.solids.get(&solid)?;
        let key = match self.solid(solid)?.source.face_name(index) {
            FaceName::Swept(origin) => FaceKey::Swept(origin),
            _ => FaceKey::Index(index),
        };
        Some(FaceRef { feature, solid: k, face: key })
    }

    /// The frame a sketch on face `face` of top body `id` takes, `None` for
    /// a face that is not flat: by the rule the evaluation places sketches
    /// on faces with, Z the face's outward normal.
    pub fn face_frame(&self, id: BodyId, face: u32) -> Option<Transform> {
        let (solid_id, index) = self.face_source(id, face)?;
        let solid = self.solid(solid_id)?;
        let mesh = solid.source.mesh(self.tolerance);
        let found = mesh.faces.get(index as usize)?;
        let [world, _] = evaluate::face_frame(solid, found, found.reversed != self.subtracted(id, solid_id))?;
        Some(world)
    }

    /// What solid `solid` is placed on, where it comes from a sketch on a
    /// face: the solid at the start of that chain, and `solid`'s frame
    /// relative to its unscaled axes.
    pub(super) fn anchor(&self, solid: BodyId) -> Option<(BodyId, Transform)> {
        self.evaluation.anchors.get(&solid).copied()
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
        self.evaluation.bodies.binary_search_by_key(&id, |body| body.id)
    }

    fn evaluate(&mut self) {
        self.evaluation = evaluate::evaluate(&self.features[..self.rollback], self.tolerance, &mut self.cache);
    }

    /// Ids that are not in the document are skipped, and left out of the inverse.
    fn apply(&mut self, command: Command) -> Command {
        let inverse = match command {
            Command::AddFeatures(features) => {
                let mut added = Vec::with_capacity(features.len());
                for (index, feature) in features {
                    if self.position(feature.id).is_none() {
                        let index = index.min(self.features.len());
                        if index <= self.rollback {
                            self.rollback += 1;
                        }
                        self.next_id = self.next_id.max(feature.id.0 + 1);
                        added.push(feature.id);
                        self.features.insert(index, feature);
                    }
                }
                Command::RemoveFeatures(added)
            }
            Command::RemoveFeatures(ids) => {
                let mut indices: Vec<usize> = ids.iter().filter_map(|&id| self.position(id)).collect();
                indices.sort_unstable();
                indices.dedup();
                let mut removed = Vec::with_capacity(indices.len());
                for &index in indices.iter().rev() {
                    if index < self.rollback {
                        self.rollback -= 1;
                    }
                    removed.push((index, self.features.remove(index)));
                }
                removed.reverse();
                Command::AddFeatures(removed)
            }
            Command::SetFeatures(features) => Command::SetFeatures(
                (features.into_iter())
                    .filter_map(|feature| {
                        let i = self.position(feature.id)?;
                        Some(std::mem::replace(&mut self.features[i], feature))
                    })
                    .collect(),
            ),
            Command::SetTransforms(moves) => Command::SetTransforms(
                (moves.into_iter())
                    .filter_map(|(id, transform)| {
                        let i = self.position(id)?;
                        let placement = match &mut self.features[i].kind {
                            FeatureKind::Solid(solid) => &mut solid.transform,
                            FeatureKind::Sketch(SketchFeature { plane: SketchPlane::Placed(frame), .. }) => frame,
                            _ => return None,
                        };
                        Some((id, std::mem::replace(placement, transform)))
                    })
                    .collect(),
            ),
            Command::SetRollback(rollback) => {
                Command::SetRollback(std::mem::replace(&mut self.rollback, rollback.min(self.features.len())))
            }
        };
        self.evaluate();
        inverse
    }
}

/// Whether applying `command` left the document as it was, given the inverse
/// it returned.
fn unchanged(command: &Command, inverse: &Command) -> bool {
    command == inverse
        || match inverse {
            Command::AddFeatures(features) => features.is_empty(),
            Command::RemoveFeatures(ids) => ids.is_empty(),
            Command::SetFeatures(features) => features.is_empty(),
            Command::SetTransforms(moves) => moves.is_empty(),
            Command::SetRollback(_) => false,
        }
}

/// A document with one box of edge 2 on the origin, not an undo step.
/// A document without features.
impl Default for Document {
    fn default() -> Self {
        Self::with_tolerance(DEFAULT_TOLERANCE)
    }
}

/// What a pick hit, as [`Document::sheet_at`] takes it.
#[derive(Clone, Copy, Debug)]
pub struct RayHit {
    /// How far along the ray, in lengths of its direction.
    pub distance: f64,
    /// The point hit, on its surface.
    pub point: Vec3,
    /// How far off its surface `point` can lie.
    pub precision: f64,
}

/// Where a ray meets an origin plane's square.
#[derive(Clone, Copy, Debug)]
pub struct PlaneHit {
    pub plane: OriginPlane,
    /// How far along the ray, in lengths of its direction.
    pub distance: f64,
    pub point: Vec3,
    /// The points of the square's outline straight across from `point`
    /// along each of its sides' directions.
    pub outline: [Vec3; 2],
}

/// Where the ray from `origin` along `along` meets the XY plane of `frame`:
/// how far along (in lengths of `along`, not behind it), and the point in
/// the frame.
fn ray_meets(origin: Vec3, along: Vec3, frame: Transform) -> Option<(f64, Vec3)> {
    let world = math::ray_plane(origin, along, frame.translation, frame.rotation.rotate(Vec3::Z))?;
    let distance = (world - origin).dot(along) / along.dot(along);
    let local = frame.matrix().inverse()?.transform_point(world);
    (distance >= 0.0).then_some((distance, local))
}

//! Features into bodies: each feature in order adds a body or puts a
//! boolean over one, so a body's whole expression stays one recipe tree,
//! evaluated from its solids in one arrangement. A feature that cannot be
//! evaluated is skipped and its error kept; the features after it go on.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, OnceLock};

use super::feature::{Combine, Extrude, FaceKey, FaceRef, Feature, FeatureId, FeatureKind, SketchFeature, SketchPlane};
use super::reference;
use super::source::Swept;
use super::{Body, BodyId, Op, Recipe, Solid, Source, body_sphere};
use crate::kernel::region::{Filled, Region, RegionName};
use crate::kernel::sweep::{self, RevolveError};
use crate::kernel::{Face, Mesh, Surface};
use crate::math::{Quat, Transform, Vec3};
use crate::sketch::{Entity, Sketch};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeatureError {
    /// A body it works on is gone, or used up by a feature before it.
    MissingBody(BodyId),
    /// A body it works on is an import that does not bound a solid.
    NotSolid(BodyId),
    /// Its sketch is gone or comes after it.
    MissingSketch,
    /// The face a sketch lies on is gone; it keeps its last plane.
    MissingFace,
    /// The face a sketch lies on is not flat; it keeps its last plane.
    NotPlanar,
    /// A region it sweeps is no longer in its sketch, or it has none.
    MissingRegion,
    /// A revolve's axis is not a line of its sketch.
    MissingAxis,
    /// A revolve's regions lie on both sides of its axis.
    CrossesAxis,
    /// An extrude without length, or a revolve without angle.
    Flat,
    /// An extrude through its target without one: it makes a new body.
    ThroughNothing,
    /// What of the model a sketch's reference names is gone; the
    /// reference stays where it was.
    MissingReference,
    /// A sketch cannot follow its references; its references move, the
    /// rest keeps its positions.
    Unsolved,
}

impl fmt::Display for FeatureError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            FeatureError::MissingBody(_) => write!(f, "its body is gone"),
            FeatureError::NotSolid(_) => write!(f, "a body is not a solid"),
            FeatureError::MissingSketch => write!(f, "its sketch is gone"),
            FeatureError::MissingFace => write!(f, "its face is gone"),
            FeatureError::NotPlanar => write!(f, "its face is not flat"),
            FeatureError::MissingRegion => write!(f, "a region is gone from its sketch"),
            FeatureError::MissingAxis => write!(f, "its axis is not a line of the sketch"),
            FeatureError::CrossesAxis => write!(f, "its regions cross the axis"),
            FeatureError::Flat => write!(f, "it has no length"),
            FeatureError::ThroughNothing => write!(f, "it runs through no body"),
            FeatureError::MissingReference => write!(f, "an edge it refers to is gone"),
            FeatureError::Unsolved => write!(f, "it cannot follow the edges it refers to"),
        }
    }
}

/// What evaluating the features gave.
#[derive(Default)]
pub(super) struct Evaluation {
    /// Sorted by id.
    pub bodies: Vec<Body>,
    /// Each operand's boolean.
    pub owners: HashMap<BodyId, BodyId>,
    pub errors: Vec<(FeatureId, FeatureError)>,
    /// The features each body (top or used up) is made by.
    pub makers: HashMap<BodyId, Vec<FeatureId>>,
    /// Each solid's feature and its index among that feature's solids.
    pub solids: HashMap<BodyId, (FeatureId, u32)>,
    /// Each sketch's frame.
    pub frames: HashMap<FeatureId, Transform>,
    /// The solids placed on another: the solid at the start of the chain,
    /// and their frame relative to its unscaled axes.
    pub anchors: HashMap<BodyId, (BodyId, Transform)>,
    /// Each extrude's extent along its sketch's normal, through ones' as
    /// far as their target made it.
    pub extents: HashMap<FeatureId, (f64, f64)>,
    /// The sketches whose references moved, solved again.
    pub sketches: HashMap<FeatureId, Sketch>,
    /// Each evaluated sketch's regions, made when first asked for.
    pub regions: HashMap<FeatureId, OnceLock<Vec<SketchRegion>>>,
}

/// A closed region of a sketch, as it is shown and picked.
#[derive(Clone, Debug, PartialEq)]
pub struct SketchRegion {
    pub name: RegionName,
    /// In the sketch's plane, millimetres.
    pub filled: Filled,
}

/// What evaluations keep for the next: sweeps by their inputs, and where
/// each sketch's face was last found.
#[derive(Default)]
pub(super) struct Cache {
    sweeps: HashMap<FeatureId, (SweepKey, Vec<Source>)>,
    /// With the frames found there: in the world and in the solid's axes.
    faces: HashMap<FeatureId, (FaceRef, Solid, bool, [Transform; 2])>,
    /// The faces references name: their solid, and their surface and a point of it.
    surfaces: HashMap<FaceRef, (Solid, Option<(Surface, Vec3)>)>,
}

#[derive(Clone, PartialEq)]
enum SweepKey {
    Extrude(Vec<Region>, f64, f64),
    Revolve(Vec<Region>, [[f64; 2]; 2], f64),
}

/// Ids of the nodes a feature adds; only a body's last node takes the
/// body's own id.
const INNER: u64 = 1 << 63;
/// Feature ids stay below this, so a node's id holds its feature's.
pub(super) const FEATURE_IDS: u64 = 1 << 47;
const NODE: u64 = 1 << 15;

fn inner(feature: FeatureId, role: u64) -> BodyId {
    BodyId(INNER | feature.0 << 16 | role)
}

struct State<'a> {
    features: &'a [Feature],
    tolerance: f64,
    cache: &'a mut Cache,
    nodes: Vec<Body>,
    /// Each body's last node.
    roots: HashMap<BodyId, BodyId>,
    /// Bodies another feature used up, with their last node.
    used: Vec<(BodyId, BodyId)>,
    /// The solids under each node, and whether each is subtracted there.
    leaves: HashMap<BodyId, Vec<(BodyId, bool)>>,
    /// What each sketch on a face is placed on, as `Evaluation::anchors`.
    anchors: HashMap<FeatureId, (BodyId, Transform)>,
    found: Evaluation,
}

pub(super) fn evaluate(features: &[Feature], tolerance: f64, cache: &mut Cache) -> Evaluation {
    let mut state = State {
        features,
        tolerance,
        cache,
        nodes: Vec::new(),
        roots: HashMap::new(),
        used: Vec::new(),
        leaves: HashMap::new(),
        anchors: HashMap::new(),
        found: Evaluation::default(),
    };
    for feature in features {
        if let Err(error) = state.add(feature) {
            state.found.errors.push((feature.id, error));
        }
    }
    let live: Vec<FeatureId> = features.iter().map(|f| f.id).collect();
    state.cache.sweeps.retain(|id, _| live.contains(id));
    state.cache.faces.retain(|id, _| live.contains(id));
    state.cache.surfaces.retain(|face, _| live.contains(&face.feature));
    state.finish()
}

impl State<'_> {
    fn add(&mut self, feature: &Feature) -> Result<(), FeatureError> {
        let id = feature.id;
        match &feature.kind {
            FeatureKind::Solid(solid) => {
                let leaf = self.leaf(id, 0, solid.clone());
                self.roots.insert(id.body(), leaf);
                self.found.makers.insert(id.body(), vec![id]);
            }
            FeatureKind::Sketch(sketch) => {
                let (frame, error) = match &sketch.plane {
                    SketchPlane::Placed(frame) => (*frame, None),
                    SketchPlane::OnFace { face, fallback } => match self.face_frame(id, face) {
                        Ok((frame, anchor)) => {
                            self.anchors.insert(id, anchor);
                            (frame, None)
                        }
                        Err(error) => {
                            let last = self.cache.faces.get(&id).map(|&(.., [frame, _])| frame);
                            (last.unwrap_or(*fallback), Some(error))
                        }
                    },
                };
                self.found.frames.insert(id, frame);
                self.found.regions.insert(id, OnceLock::new());
                if let Some(error) = error {
                    return Err(error);
                }
                self.follow_references(id, sketch, frame)?;
            }
            FeatureKind::Extrude(extrude) => {
                let (sketch, frame) = self.sketch(id, extrude.sketch)?;
                let regions = selected(sketch, &extrude.regions)?;
                let (from, to) = match extrude.through {
                    true => self.through(extrude, frame)?,
                    false => (extrude.from, extrude.to),
                };
                self.found.extents.insert(id, (from, to));
                let key = SweepKey::Extrude(regions, from, to);
                let sources = self.swept(id, key)?;
                self.sweep(id, sources, extrude.sketch, extrude.op)?;
            }
            FeatureKind::Revolve(revolve) => {
                let (sketch, _) = self.sketch(id, revolve.sketch)?;
                let regions = selected(sketch, &revolve.regions)?;
                let Some(&Entity::Line { start, end }) = sketch.entity(revolve.axis) else {
                    return Err(FeatureError::MissingAxis);
                };
                let axis = [start, end].map(|p| sketch.point(p).expect("a line's points"));
                let key = SweepKey::Revolve(regions, axis, revolve.angle);
                let sources = self.swept(id, key)?;
                self.sweep(id, sources, revolve.sketch, revolve.op)?;
            }
            FeatureKind::Boolean { op, target, tool } => {
                let tool_root = self.take(*tool, *target)?;
                self.combine(id, *op, *target, tool_root)?;
                let mut used = self.found.makers.remove(tool).unwrap_or_default();
                self.found.makers.entry(*target).or_default().append(&mut used);
                self.used.push((*tool, tool_root));
            }
            FeatureKind::Hole { target, hole } => {
                let tool = self.leaf(id, 0, hole.cylinder());
                self.combine(id, Op::Difference, *target, tool)?;
            }
        }
        Ok(())
    }

    /// The extent of an extrude through its target: from the sketch's plane
    /// each way it runs past the far side of the target's sphere, by 1 % of
    /// its radius, so no cap meets a face of it.
    fn through(&self, extrude: &Extrude, frame: Transform) -> Result<(f64, f64), FeatureError> {
        let Combine::With(_, target) = extrude.op else {
            return Err(FeatureError::ThroughNothing);
        };
        let root = *self.roots.get(&target).ok_or(FeatureError::MissingBody(target))?;
        let node = |id| self.nodes.iter().rev().find(|body: &&Body| body.id == id);
        let (center, radius) = body_sphere(&node, root).ok_or(FeatureError::MissingBody(target))?;
        let height = (center - frame.translation).dot(frame.rotation.rotate(Vec3::Z));
        let reach = radius * 1.01;
        let backward = extrude.from < 0.0 || extrude.to <= 0.0;
        let from = if backward { (height - reach).min(0.0) } else { 0.0 };
        let to = if extrude.to > 0.0 { (height + reach).max(0.0) } else { 0.0 };
        Ok((from, to))
    }

    /// A body's last node, taking it from the bodies: it becomes `into`'s.
    fn take(&mut self, body: BodyId, into: BodyId) -> Result<BodyId, FeatureError> {
        if body == into {
            return Err(FeatureError::MissingBody(body));
        }
        self.solid_check(into)?;
        self.solid_check(body)?;
        self.roots.remove(&body).ok_or(FeatureError::MissingBody(body))
    }

    /// `op` of body `target` and the node `tool`, as `feature`'s node.
    fn combine(&mut self, feature: FeatureId, op: Op, target: BodyId, tool: BodyId) -> Result<(), FeatureError> {
        self.solid_check(target)?;
        let root = *self.roots.get(&target).ok_or(FeatureError::MissingBody(target))?;
        let node = inner(feature, NODE);
        self.boolean(node, op, [root, tool]);
        self.roots.insert(target, node);
        let makers = self.found.makers.entry(target).or_default();
        if !makers.contains(&feature) {
            makers.push(feature);
        }
        Ok(())
    }

    fn boolean(&mut self, node: BodyId, op: Op, operands: [BodyId; 2]) {
        let mut leaves = self.leaves[&operands[0]].clone();
        let flip = op == Op::Difference;
        leaves.extend(self.leaves[&operands[1]].iter().map(|&(leaf, subtracted)| (leaf, subtracted != flip)));
        self.leaves.insert(node, leaves);
        self.nodes.push(Body { id: node, recipe: Recipe::Boolean { op, operands } });
    }

    fn leaf(&mut self, feature: FeatureId, index: u32, solid: Solid) -> BodyId {
        let node = inner(feature, u64::from(index));
        self.leaves.insert(node, vec![(node, false)]);
        self.found.solids.insert(node, (feature, index));
        self.nodes.push(Body { id: node, recipe: Recipe::Solid(solid) });
        node
    }

    /// Fails when a solid of the body is an import that does not bound one.
    fn solid_check(&self, body: BodyId) -> Result<(), FeatureError> {
        let root = self.roots.get(&body).ok_or(FeatureError::MissingBody(body))?;
        let solid = |leaf: &BodyId| match &self.node(*leaf).recipe {
            Recipe::Solid(solid) => solid.source.solid(),
            Recipe::Boolean { .. } => true,
        };
        match self.leaves[root].iter().all(|(leaf, _)| solid(leaf)) {
            true => Ok(()),
            false => Err(FeatureError::NotSolid(body)),
        }
    }

    fn node(&self, id: BodyId) -> &Body {
        self.nodes.iter().rev().find(|body| body.id == id).expect("a node made before")
    }

    /// The sketch of a sweep and its frame: a sketch before it.
    fn sketch(&self, feature: FeatureId, sketch: FeatureId) -> Result<(&Sketch, Transform), FeatureError> {
        let before = self.features.iter().take_while(|f| f.id != feature);
        match before.into_iter().find(|f| f.id == sketch).map(|f| &f.kind) {
            Some(FeatureKind::Sketch(s)) => Ok((self.found.sketches.get(&sketch).unwrap_or(&s.sketch), self.found.frames[&sketch])),
            _ => Err(FeatureError::MissingSketch),
        }
    }

    /// The sweep's solids, one per region, from the cache when its inputs
    /// did not change.
    fn swept(&mut self, feature: FeatureId, key: SweepKey) -> Result<Vec<Source>, FeatureError> {
        if let Some((cached, sources)) = self.cache.sweeps.get(&feature)
            && *cached == key
        {
            return Ok(sources.clone());
        }
        let tolerance = self.tolerance;
        let flat = match &key {
            SweepKey::Extrude(_, from, to) => from == to,
            SweepKey::Revolve(.., angle) => *angle == 0.0,
        };
        if flat {
            return Err(FeatureError::Flat);
        }
        let sources: Vec<Source> = match &key {
            SweepKey::Extrude(regions, from, to) => (regions.iter())
                .map(|r| Swept::source("Extrude", sweep::extrude(r, from.min(*to), from.max(*to), tolerance)))
                .collect(),
            SweepKey::Revolve(regions, [a, b], angle) => {
                // A negative angle turns the other way round the axis.
                let direction = [(b[0] - a[0]) * angle.signum(), (b[1] - a[1]) * angle.signum()];
                let axis = (*a, direction);
                let angle = angle.abs().min(std::f64::consts::TAU);
                (regions.iter())
                    .map(|r| match sweep::revolve(r, axis, angle, tolerance) {
                        Ok(swept) => Ok(Swept::source("Revolve", swept)),
                        Err(RevolveError::CrossesAxis) => Err(FeatureError::CrossesAxis),
                    })
                    .collect::<Result<_, _>>()?
            }
        };
        self.cache.sweeps.insert(feature, (key, sources.clone()));
        Ok(sources)
    }

    /// The sweep's solids placed on the sketch's frame, and on what the
    /// sketch is placed on, united, then made a body or combined with one.
    fn sweep(&mut self, feature: FeatureId, sources: Vec<Source>, sketch: FeatureId, op: Combine) -> Result<(), FeatureError> {
        if let Combine::With(_, target) = op {
            self.solid_check(target)?;
        }
        let frame = self.found.frames[&sketch];
        let anchor = self.anchors.get(&sketch).copied();
        let mut root = None;
        for (k, source) in sources.into_iter().enumerate() {
            let leaf = self.leaf(feature, k as u32, Solid { source, transform: frame });
            if let Some(anchor) = anchor {
                self.found.anchors.insert(leaf, anchor);
            }
            root = Some(match root {
                None => leaf,
                Some(united) => {
                    let node = inner(feature, NODE + k as u64);
                    self.boolean(node, Op::Union, [united, leaf]);
                    node
                }
            });
        }
        let tool = root.ok_or(FeatureError::MissingRegion)?;
        match op {
            Combine::New => {
                self.roots.insert(feature.body(), tool);
                self.found.makers.insert(feature.body(), vec![feature]);
                Ok(())
            }
            Combine::With(op, target) => self.combine(feature, op, target, tool),
        }
    }

    /// The frame on a face (`face_frame`), and what it is placed on: the
    /// face's solid, or where that solid is placed on another, the start of
    /// that chain.
    fn face_frame(&mut self, sketch: FeatureId, face: &FaceRef) -> Result<(Transform, (BodyId, Transform)), FeatureError> {
        let leaf = (self.found.solids.iter())
            .find(|(_, made)| **made == (face.feature, face.solid))
            .map(|(&leaf, _)| leaf)
            .ok_or(FeatureError::MissingFace)?;
        let Recipe::Solid(solid) = self.node(leaf).recipe.clone() else { unreachable!() };
        let subtracted = self.subtracted(leaf);
        let anchored = |[world, local]: [Transform; 2]| {
            let anchor = match self.found.anchors.get(&leaf) {
                Some(&(start, on)) => (start, on.place(&local)),
                None => (leaf, local),
            };
            (world, anchor)
        };
        if let Some((f, s, sub, frames)) = self.cache.faces.get(&sketch)
            && (*f, s, *sub) == (*face, &solid, subtracted)
        {
            return Ok(anchored(*frames));
        }
        let mesh: Arc<Mesh> = solid.source.mesh(self.tolerance);
        let index = match face.face {
            FaceKey::Index(i) => Some(i as usize),
            FaceKey::Swept(origin) => solid.source.swept_face(origin),
        };
        let found = index.and_then(|i| mesh.faces.get(i)).ok_or(FeatureError::MissingFace)?;
        let frames = face_frame(&solid, found, found.reversed != subtracted).ok_or(FeatureError::NotPlanar)?;
        let anchor = anchored(frames);
        self.cache.faces.insert(sketch, (*face, solid, subtracted, frames));
        Ok(anchor)
    }

    /// Places a sketch's references where the model is now and solves it
    /// again when one moved.
    fn follow_references(&mut self, id: FeatureId, feature: &SketchFeature, frame: Transform) -> Result<(), FeatureError> {
        let mut sketch = feature.sketch.clone();
        let (mut moved, mut missing) = (false, false);
        for (&entity, model) in &feature.references {
            let Some(now) = sketch.reference(entity) else { continue };
            for face in model.faces() {
                self.face_surface(&face);
            }
            let surfaces = &self.cache.surfaces;
            let placed = reference::place(model, frame, now, |face| surfaces.get(face).and_then(|(_, found)| *found));
            match placed {
                Some(to) if to != now => {
                    sketch.place_reference(entity, to);
                    moved = true;
                }
                Some(_) => {}
                None => missing = true,
            }
        }
        if moved {
            // Unsolved, the references stay where the model is, so what no
            // longer holds shows.
            let solved = sketch.solve();
            self.found.sketches.insert(id, sketch);
            if !solved {
                return Err(FeatureError::Unsolved);
            }
        }
        match missing {
            true => Err(FeatureError::MissingReference),
            false => Ok(()),
        }
    }

    /// Finds the surface of a face a reference names, among the solids
    /// made so far, and keeps it while its solid stays the same.
    fn face_surface(&mut self, face: &FaceRef) {
        let leaf = (self.found.solids.iter()).find(|(_, made)| **made == (face.feature, face.solid)).map(|(&leaf, _)| leaf);
        let Some(leaf) = leaf else {
            self.cache.surfaces.remove(face);
            return;
        };
        let Recipe::Solid(solid) = &self.node(leaf).recipe else { unreachable!() };
        if self.cache.surfaces.get(face).is_some_and(|(s, _)| s == solid) {
            return;
        }
        let found = reference::face_surface(solid, face.face, self.tolerance);
        self.cache.surfaces.insert(*face, (solid.clone(), found));
    }

    /// Whether a solid is subtracted in the body it is part of now.
    fn subtracted(&self, leaf: BodyId) -> bool {
        (self.roots.values())
            .find_map(|root| self.leaves[root].iter().find(|(l, _)| *l == leaf).map(|&(_, s)| s))
            .unwrap_or(false)
    }

    /// The bodies, each body's last node named after it.
    fn finish(mut self) -> Evaluation {
        let names: HashMap<BodyId, BodyId> =
            (self.roots.iter().map(|(&body, &root)| (root, body))).chain(self.used.iter().map(|&(body, root)| (root, body))).collect();
        let name = |id: BodyId| names.get(&id).copied().unwrap_or(id);
        let mut bodies: Vec<Body> = (self.nodes.into_iter())
            .map(|mut body| {
                body.id = name(body.id);
                if let Recipe::Boolean { operands, .. } = &mut body.recipe {
                    *operands = operands.map(name);
                }
                body
            })
            .collect();
        bodies.sort_by_key(|body| body.id);
        for body in &bodies {
            if let Recipe::Boolean { operands, .. } = body.recipe {
                self.found.owners.extend(operands.map(|operand| (operand, body.id)));
            }
        }
        self.found.solids = (self.found.solids.into_iter()).map(|(leaf, made)| (name(leaf), made)).collect();
        self.found.anchors = (self.found.anchors.into_iter()).map(|(leaf, (start, frame))| (name(leaf), (name(start), frame))).collect();
        // Nodes of failed features that no body reached are dropped.
        let reached: Vec<BodyId> = {
            let mut reached = Vec::new();
            let mut stack: Vec<BodyId> = self.roots.keys().copied().collect();
            while let Some(id) = stack.pop() {
                reached.push(id);
                if let Ok(i) = bodies.binary_search_by_key(&id, |b| b.id)
                    && let Recipe::Boolean { operands, .. } = bodies[i].recipe
                {
                    stack.extend(operands);
                }
            }
            reached
        };
        bodies.retain(|body| reached.contains(&body.id));
        self.found.owners.retain(|operand, _| reached.contains(operand));
        self.found.solids.retain(|leaf, _| reached.contains(leaf));
        self.found.anchors.retain(|leaf, (start, _)| reached.contains(leaf) && reached.contains(start));
        self.found.bodies = bodies;
        self.found
    }
}

/// The regions of `sketch` named by `wanted`.
fn selected(sketch: &Sketch, wanted: &[RegionName]) -> Result<Vec<Region>, FeatureError> {
    let mut profiles = sketch.profiles();
    let regions: Option<Vec<Region>> = wanted
        .iter()
        .map(|name| profiles.iter().position(|r| r.name() == *name).map(|i| profiles.swap_remove(i)))
        .collect();
    regions.filter(|r| !r.is_empty()).ok_or(FeatureError::MissingRegion)
}

/// The frame a sketch on `face` of `solid` takes, `None` for a face that is
/// not flat: in the world, and relative to the solid's unscaled axes, where
/// it is built, so that it lies exactly on a face along those axes whatever
/// the solid's turn. Z is the face's normal, turned around with `flip`, X
/// by the rule for planes in the world.
pub(super) fn face_frame(solid: &Solid, face: &Face, flip: bool) -> Option<[Transform; 2]> {
    let Surface::Plane { origin, normal } = face.surface else {
        return None;
    };
    let s = solid.transform.scale;
    let origin = Vec3::new(origin.x * s.x, origin.y * s.y, origin.z * s.z);
    let normal = Vec3::new(normal.x / s.x, normal.y / s.y, normal.z / s.z).normalize();
    let normal = if flip { -normal } else { normal };
    let axes = solid.transform.rigid();
    let x = axes.rotation.inverse().rotate(plane_x(axes.rotation.rotate(normal)));
    let local = frame_along(origin, normal, x);
    Some([axes.place(&local), local])
}

/// The X of a plane's frame: the world's X laid onto the plane, the world's
/// Y where X stands nearly upright on it.
fn plane_x(normal: Vec3) -> Vec3 {
    let reference = if normal.x.abs() > 0.9 { Vec3::Y } else { Vec3::X };
    (reference - normal * reference.dot(normal)).normalize()
}

/// A frame at `origin` whose Z is `normal` and whose X is `x` laid onto its
/// plane. Its turn is the shortest one onto `normal`, then one around it,
/// so a normal along an axis makes a turn that keeps that axis exactly.
fn frame_along(origin: Vec3, normal: Vec3, x: Vec3) -> Transform {
    let turn = Quat::between(Vec3::Z, normal);
    let turned = turn.rotate(Vec3::X);
    let angle = turned.cross(x).dot(normal).atan2(turned.dot(x));
    Transform {
        translation: origin,
        rotation: (Quat::from_axis_angle(normal, angle) * turn).normalize(),
        scale: Vec3::ONE,
    }
}

//! The features a part is made of, in order: what the user edits. Bodies
//! are what evaluating them gives (`doc/evaluate.rs`).

use std::collections::{BTreeMap, HashMap};

use super::{BodyId, Hole, ModelRef, Op, Solid, Source, op_name};
use crate::kernel::region::RegionName;
use crate::kernel::sweep::Origin;
use std::f64::consts::{FRAC_PI_2, TAU};

use crate::math::{Quat, Transform, Vec3};
use crate::sketch::{EntityId, Sketch};

/// Names a feature for the document's whole life, like a [`BodyId`]: a
/// body is named by the feature that made it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FeatureId(pub u64);

impl FeatureId {
    /// The body this feature makes, if it makes one.
    pub fn body(self) -> BodyId {
        BodyId(self.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Feature {
    pub id: FeatureId,
    pub kind: FeatureKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FeatureKind {
    /// A new body: a shape or an import, placed by its transform.
    Solid(Solid),
    Sketch(SketchFeature),
    Extrude(Extrude),
    Revolve(Revolve),
    /// `op` of two bodies: `target` keeps its name, `tool` is used up.
    Boolean { op: Op, target: BodyId, tool: BodyId },
    Hole { target: BodyId, hole: Hole },
}

impl Feature {
    /// Its name in the history and the feature list.
    pub fn name(&self) -> String {
        match &self.kind {
            FeatureKind::Solid(solid) => match &solid.source {
                Source::Import(import) => format!("Import {}", import.name),
                source => format!("Add {}", source.name()),
            },
            FeatureKind::Sketch(_) => "Sketch".into(),
            FeatureKind::Extrude(_) => "Extrude".into(),
            FeatureKind::Revolve(_) => "Revolve".into(),
            FeatureKind::Boolean { op, .. } => op_name(*op).into(),
            FeatureKind::Hole { .. } => "Hole".into(),
        }
    }

    /// What it is called in the feature list before its number: its kind,
    /// a shape's name, an import's file name.
    fn kind_name(&self) -> &str {
        match &self.kind {
            FeatureKind::Solid(solid) => solid.source.name(),
            FeatureKind::Sketch(_) => "Sketch",
            FeatureKind::Extrude(_) => "Extrude",
            FeatureKind::Revolve(_) => "Revolve",
            FeatureKind::Boolean { op, .. } => op_name(*op),
            FeatureKind::Hole { .. } => "Hole",
        }
    }

    /// The body its result goes into: the one it makes, else the one it
    /// changes; none for a sketch.
    pub fn result_body(&self) -> Option<BodyId> {
        match &self.kind {
            FeatureKind::Solid(_) => Some(self.id.body()),
            FeatureKind::Sketch(_) => None,
            FeatureKind::Extrude(Extrude { op, .. }) | FeatureKind::Revolve(Revolve { op, .. }) => {
                Some(op.target().unwrap_or(self.id.body()))
            }
            FeatureKind::Boolean { target, .. } | FeatureKind::Hole { target, .. } => Some(*target),
        }
    }

    /// The features it refers to, and the bodies.
    pub fn references(&self) -> (Vec<FeatureId>, Vec<BodyId>) {
        match &self.kind {
            FeatureKind::Solid(_) => (Vec::new(), Vec::new()),
            FeatureKind::Sketch(sketch) => {
                let mut features: Vec<FeatureId> = sketch.references.values().flat_map(ModelRef::faces).map(|f| f.feature).collect();
                if let SketchPlane::OnFace { face, .. } = &sketch.plane {
                    features.push(face.feature);
                }
                features.sort_unstable();
                features.dedup();
                (features, Vec::new())
            }
            FeatureKind::Extrude(Extrude { sketch, op, .. }) | FeatureKind::Revolve(Revolve { sketch, op, .. }) => {
                (vec![*sketch], op.target().into_iter().collect())
            }
            FeatureKind::Boolean { target, tool, .. } => (Vec::new(), vec![*target, *tool]),
            FeatureKind::Hole { target, .. } => (Vec::new(), vec![*target]),
        }
    }

    /// The same feature with its references mapped.
    pub fn mapped(&self, feature: impl Fn(FeatureId) -> FeatureId, body: impl Fn(BodyId) -> BodyId) -> FeatureKind {
        let mut kind = self.kind.clone();
        match &mut kind {
            FeatureKind::Solid(_) => {}
            FeatureKind::Sketch(sketch) => {
                if let SketchPlane::OnFace { face, .. } = &mut sketch.plane {
                    face.feature = feature(face.feature);
                }
                for face in sketch.references.values_mut().flat_map(ModelRef::faces_mut) {
                    face.feature = feature(face.feature);
                }
            }
            FeatureKind::Extrude(Extrude { sketch, op, .. }) | FeatureKind::Revolve(Revolve { sketch, op, .. }) => {
                *sketch = feature(*sketch);
                if let Combine::With(_, target) = op {
                    *target = body(*target);
                }
            }
            FeatureKind::Boolean { target, tool, .. } => {
                *target = body(*target);
                *tool = body(*tool);
            }
            FeatureKind::Hole { target, .. } => *target = body(*target),
        }
        kind
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SketchFeature {
    pub plane: SketchPlane,
    pub sketch: Sketch,
    /// What of the model each of the sketch's references is.
    pub references: BTreeMap<EntityId, ModelRef>,
}

/// A plane through the origin that every document has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OriginPlane {
    Top,
    Front,
    Right,
}

impl OriginPlane {
    pub const ALL: [Self; 3] = [Self::Top, Self::Front, Self::Right];

    /// Its frame: top (XY, facing +Z), front (XZ, facing -Y) and right (YZ,
    /// facing +X), each with the sketch's Y along the world's Z where it can.
    pub fn frame(self) -> Transform {
        let turned = |axis: Vec3, angle: f64| Transform { rotation: Quat::from_axis_angle(axis.normalize(), angle), ..Transform::IDENTITY };
        match self {
            Self::Top => Transform::IDENTITY,
            Self::Front => turned(Vec3::X, FRAC_PI_2),
            Self::Right => turned(Vec3::ONE, TAU / 3.0),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Top => "Top",
            Self::Front => "Front",
            Self::Right => "Right",
        }
    }
}

/// Where a sketch lies: its frame maps the sketch's X and Y into the world,
/// its Z is the sketch's normal.
#[derive(Clone, Debug, PartialEq)]
pub enum SketchPlane {
    /// On its own frame (an origin plane, or one moved since).
    Placed(Transform),
    /// On a planar face, found by its stable name each time the part is
    /// evaluated; `fallback` places it when the face is gone and the
    /// evaluation has not found it before.
    OnFace { face: FaceRef, fallback: Transform },
}

/// A face by its stable name: the feature that made its solid, which of
/// that feature's solids, and the face there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FaceRef {
    pub feature: FeatureId,
    pub solid: u32,
    pub face: FaceKey,
}

/// A face of a solid: a shape's or an import's by index (the same for
/// every shape of a kind), a sweep's by where it comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FaceKey {
    Index(u32),
    Swept(Origin),
}

/// What a sweep does with the bodies before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Combine {
    New,
    /// `op` of the body and the sweep, as a boolean feature does.
    With(Op, BodyId),
}

impl Combine {
    pub fn target(self) -> Option<BodyId> {
        match self {
            Combine::New => None,
            Combine::With(_, target) => Some(target),
        }
    }
}

/// Regions of a sketch swept along its normal from `from` to `to`.
#[derive(Clone, Debug, PartialEq)]
pub struct Extrude {
    pub sketch: FeatureId,
    /// Each region by its name (`Region::name`).
    pub regions: Vec<RegionName>,
    pub from: f64,
    pub to: f64,
    pub op: Combine,
    /// It runs through its target, past the target's far side, from the
    /// sketch's plane each way `from` and `to` run (against the normal
    /// where neither does).
    pub through: bool,
}

/// Regions of a sketch turned by `angle` around one of its lines.
#[derive(Clone, Debug, PartialEq)]
pub struct Revolve {
    pub sketch: FeatureId,
    pub regions: Vec<RegionName>,
    pub axis: EntityId,
    pub angle: f64,
    pub op: Combine,
}

/// The features' names in the feature list: each kind numbered in the order
/// of the list ("Extrude 2"), an import by its file's name.
pub fn list_names(features: &[Feature]) -> Vec<String> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    features
        .iter()
        .map(|feature| {
            let kind = feature.kind_name();
            if let FeatureKind::Solid(Solid { source: Source::Import(_), .. }) = feature.kind {
                return kind.to_string();
            }
            let count = counts.entry(kind).or_default();
            *count += 1;
            format!("{kind} {count}")
        })
        .collect()
}

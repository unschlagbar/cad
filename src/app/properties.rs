//! What the field panels show and what an edit in them does: the active
//! body's properties, changed by new commands, and the last operation,
//! changed in place (`Document::amend`).

use crate::{
    doc::{BodyId, Command, Feature, FeatureId, FeatureKind, Hole, Solid, Source, Space, TransformValue, transformed},
    kernel::Shape,
    math::{Quat, Transform, Vec3},
    ui::{Field, Row},
};

/// The last undo step, while its panel can still change it.
#[derive(Clone, Debug)]
pub enum LastOp {
    /// A confirmed `G`, `R` or `S`.
    Transform {
        start: Vec<(FeatureId, Transform)>,
        pivot: Vec3,
        space: Space,
        value: TransformValue,
    },
    /// A body from the add menu: feature `id`, added at index `at`.
    Add { at: usize, id: FeatureId, solid: Solid },
    /// A hole in `target`: feature `id`, added at index `at`.
    Hole {
        at: usize,
        id: FeatureId,
        target: BodyId,
        hole: Hole,
    },
}

impl LastOp {
    pub fn title(&self) -> &str {
        match self {
            LastOp::Transform { value, .. } => match value {
                TransformValue::Move(_) => "Move",
                TransformValue::Rotate { .. } => "Rotate",
                TransformValue::Scale(_) => "Scale",
            },
            LastOp::Add { solid, .. } => solid.source.name(),
            LastOp::Hole { .. } => "Hole",
        }
    }

    pub fn rows(&self) -> Vec<Row<'static>> {
        match self {
            LastOp::Transform { value, .. } => vec![match value {
                TransformValue::Move(_) => Row {
                    caption: "Distance",
                    fields: &Field::MOVE,
                },
                TransformValue::Rotate { .. } => Row {
                    caption: "Angle",
                    fields: &[Field::Turn],
                },
                TransformValue::Scale(_) => Row {
                    caption: "Factor",
                    fields: &Field::FACTOR,
                },
            }],
            LastOp::Add { solid, .. } => {
                let mut rows = vec![Row {
                    caption: "Location",
                    fields: &Field::LOCATION,
                }];
                rows.extend(dimension_rows(solid));
                rows
            }
            LastOp::Hole { .. } => vec![
                Row {
                    caption: "Diameter",
                    fields: &[Field::Diameter],
                },
                Row {
                    caption: "Depth",
                    fields: &[Field::Depth],
                },
            ],
        }
    }

    /// The value `field` shows, in model units and radians.
    pub fn value(&self, field: Field) -> f64 {
        match (self, field) {
            (LastOp::Transform { value, .. }, field) => match (*value, field) {
                (TransformValue::Move(delta), Field::Move(i)) => delta.to_array()[i],
                (TransformValue::Rotate { angle, .. }, Field::Turn) => angle,
                (TransformValue::Scale(factors), Field::Factor(i)) => factors.to_array()[i],
                _ => 0.0,
            },
            (LastOp::Add { solid, .. }, field) => solid_value(solid, field),
            (LastOp::Hole { hole, .. }, Field::Diameter) => hole.diameter,
            (LastOp::Hole { hole, .. }, Field::Depth) => hole.depth,
            (LastOp::Hole { .. }, _) => 0.0,
        }
    }

    /// The operation with `field` set to `value`.
    pub fn with(&self, field: Field, value: f64) -> LastOp {
        let mut op = self.clone();
        match &mut op {
            LastOp::Transform { value: v, .. } => match (v, field) {
                (TransformValue::Move(delta), Field::Move(i)) => *delta = set(*delta, i, value),
                (TransformValue::Rotate { angle, .. }, Field::Turn) => *angle = value,
                (TransformValue::Scale(factors), Field::Factor(i)) => {
                    *factors = set(*factors, i, value)
                }
                _ => {}
            },
            LastOp::Add { solid, .. } => *solid = solid_with(solid, field, value),
            LastOp::Hole { hole, .. } => match field {
                Field::Diameter => hole.diameter = value,
                Field::Depth => hole.depth = value,
                _ => {}
            },
        }
        op
    }

    /// The command of the step as the operation stands.
    pub fn command(&self) -> Command {
        match self {
            LastOp::Transform {
                start,
                pivot,
                space,
                value,
            } => transformed(start, *pivot, *value, *space),
            LastOp::Add { at, id, solid } => {
                Command::AddFeatures(vec![(*at, Feature { id: *id, kind: FeatureKind::Solid(solid.clone()) })])
            }
            LastOp::Hole { at, id, target, hole } => Command::AddFeatures(vec![(
                *at,
                Feature { id: *id, kind: FeatureKind::Hole { target: *target, hole: *hole } },
            )]),
        }
    }
}

/// The rows of a solid's properties.
pub fn solid_rows(solid: &Solid) -> Vec<Row<'static>> {
    let mut rows = vec![
        Row {
            caption: "Location",
            fields: &Field::LOCATION,
        },
        Row {
            caption: "Rotation",
            fields: &Field::ROTATION,
        },
        Row {
            caption: "Scale",
            fields: &Field::SCALE,
        },
    ];
    rows.extend(dimension_rows(solid));
    rows
}

fn dimension_rows(solid: &Solid) -> impl Iterator<Item = Row<'static>> {
    let names = solid.source.shape().map_or(&[][..], Shape::dimension_names);
    names
        .iter()
        .zip(&Field::DIMENSIONS)
        .map(|(name, field)| Row {
            caption: name,
            fields: std::slice::from_ref(field),
        })
}

/// The value of `field` for `solid`, in model units and radians.
pub fn solid_value(solid: &Solid, field: Field) -> f64 {
    let t = &solid.transform;
    match field {
        Field::Location(i) => t.translation.to_array()[i],
        Field::Rotation(i) => t.rotation.to_euler().to_array()[i],
        Field::Scale(i) => t.scale.to_array()[i],
        Field::Dimension(i) => solid.source.shape().map_or(0.0, |shape| shape.dimensions()[i]),
        Field::Move(_) | Field::Turn | Field::Factor(_) | Field::Diameter | Field::Depth => 0.0,
    }
}

/// `solid` with `field` set to `value`.
pub fn solid_with(solid: &Solid, field: Field, value: f64) -> Solid {
    let mut solid = solid.clone();
    let t = &mut solid.transform;
    match field {
        Field::Location(i) => t.translation = set(t.translation, i, value),
        Field::Rotation(i) => t.rotation = Quat::from_euler(set(t.rotation.to_euler(), i, value)),
        Field::Scale(i) => t.scale = set(t.scale, i, value),
        Field::Dimension(i) => {
            if let Source::Shape(shape) = &mut solid.source {
                *shape = shape.with_dimension(i, value);
            }
        }
        Field::Move(_) | Field::Turn | Field::Factor(_) | Field::Diameter | Field::Depth => {}
    }
    solid
}

/// The command that gives a solid placed by feature `id`, now `solid`, the
/// edited `edited`: its feature's shape, or its placement.
pub fn solid_command(id: FeatureId, solid: &Solid, edited: &Solid) -> Command {
    match edited.source != solid.source {
        true => Command::SetFeatures(vec![Feature { id, kind: FeatureKind::Solid(edited.clone()) }]),
        false => Command::SetTransforms(vec![(id, edited.transform)]),
    }
}

fn set(v: Vec3, i: usize, value: f64) -> Vec3 {
    let mut a = v.to_array();
    a[i] = value;
    a.into()
}

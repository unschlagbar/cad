//! What the field panels show and what an edit in them does: the active
//! body's properties, changed by new commands, and the last operation,
//! changed in place (`Document::amend`).

use crate::{
    doc::{Body, BodyId, Command, Space, TransformValue, transformed},
    math::{Quat, Transform, Vec3},
    ui::{Field, Row},
};

/// The last undo step, while its panel can still change it.
#[derive(Clone, Debug)]
pub enum LastOp {
    /// A confirmed `G`, `R` or `S`.
    Transform {
        start: Vec<(BodyId, Transform)>,
        pivot: Vec3,
        space: Space,
        value: TransformValue,
    },
    /// A body from the add menu.
    Add(Body),
}

impl LastOp {
    pub fn title(&self) -> &'static str {
        match self {
            LastOp::Transform { value, .. } => match value {
                TransformValue::Move(_) => "Move",
                TransformValue::Rotate { .. } => "Rotate",
                TransformValue::Scale(_) => "Scale",
            },
            LastOp::Add(body) => body.shape.name(),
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
            LastOp::Add(body) => {
                let mut rows = vec![Row {
                    caption: "Location",
                    fields: &Field::LOCATION,
                }];
                rows.extend(dimension_rows(body));
                rows
            }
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
            (LastOp::Add(body), field) => body_value(body, field),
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
            LastOp::Add(body) => *body = body_with(body, field, value),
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
            LastOp::Add(body) => Command::AddBodies(vec![*body]),
        }
    }
}

/// The rows of a body's properties.
pub fn body_rows(body: &Body) -> Vec<Row<'static>> {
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
    rows.extend(dimension_rows(body));
    rows
}

fn dimension_rows(body: &Body) -> impl Iterator<Item = Row<'static>> {
    let names = body.shape.dimension_names();
    names
        .iter()
        .zip(&Field::DIMENSIONS)
        .map(|(name, field)| Row {
            caption: name,
            fields: std::slice::from_ref(field),
        })
}

/// The value of `field` for `body`, in model units and radians.
pub fn body_value(body: &Body, field: Field) -> f64 {
    let t = &body.transform;
    match field {
        Field::Location(i) => t.translation.to_array()[i],
        Field::Rotation(i) => t.rotation.to_euler().to_array()[i],
        Field::Scale(i) => t.scale.to_array()[i],
        Field::Dimension(i) => body.shape.dimensions()[i],
        Field::Move(_) | Field::Turn | Field::Factor(_) => 0.0,
    }
}

/// `body` with `field` set to `value`.
pub fn body_with(body: &Body, field: Field, value: f64) -> Body {
    let mut body = *body;
    let t = &mut body.transform;
    match field {
        Field::Location(i) => t.translation = set(t.translation, i, value),
        Field::Rotation(i) => t.rotation = Quat::from_euler(set(t.rotation.to_euler(), i, value)),
        Field::Scale(i) => t.scale = set(t.scale, i, value),
        Field::Dimension(i) => body.shape = body.shape.with_dimension(i, value),
        Field::Move(_) | Field::Turn | Field::Factor(_) => {}
    }
    body
}

/// The command that gives `body` the edited `edited`: its shape or its transform.
pub fn body_command(body: &Body, edited: &Body) -> Command {
    match edited.shape != body.shape {
        true => Command::SetShape(body.id, edited.shape),
        false => Command::SetTransforms(vec![(body.id, edited.transform)]),
    }
}

fn set(v: Vec3, i: usize, value: f64) -> Vec3 {
    let mut a = v.to_array();
    a[i] = value;
    a.into()
}

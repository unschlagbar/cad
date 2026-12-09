use std::f64::consts::FRAC_PI_2;

use crate::app::properties::{LastOp, body_command, body_value, body_with};
use crate::doc::{Body, BodyId, Command, Space, TransformValue};
use crate::kernel::Shape;
use crate::math::{Transform, Vec3};
use crate::ui::Field;

fn body() -> Body {
    Body {
        id: BodyId(3),
        shape: Shape::Sphere { radius: 1.0 },
        transform: Transform::at(Vec3::new(1.0, 2.0, 3.0)),
    }
}

#[test]
fn a_rotation_field_sets_one_euler_angle() {
    let turned = body_with(&body(), Field::Rotation(2), FRAC_PI_2);
    assert!((body_value(&turned, Field::Rotation(2)) - FRAC_PI_2).abs() < 1e-9);
    assert!(body_value(&turned, Field::Rotation(0)).abs() < 1e-9);
    assert_eq!(turned.transform.translation, body().transform.translation);
}

#[test]
fn a_dimension_edit_sets_the_shape() {
    let body = body();
    let edited = body_with(&body, Field::Dimension(0), 4.0);
    assert_eq!(
        body_command(&body, &edited),
        Command::SetShape(body.id, Shape::Sphere { radius: 4.0 })
    );
    let moved = body_with(&body, Field::Location(0), 7.0);
    let Command::SetTransforms(moves) = body_command(&body, &moved) else {
        panic!();
    };
    assert_eq!(moves[0].1.translation, Vec3::new(7.0, 2.0, 3.0));
}

#[test]
fn a_last_move_changes_its_distance() {
    let op = LastOp::Transform {
        start: vec![(BodyId(3), Transform::IDENTITY)],
        pivot: Vec3::ZERO,
        space: Space::Global,
        value: TransformValue::Move(Vec3::X * 20.0),
    };
    assert_eq!(op.value(Field::Move(0)), 20.0);
    let op = op.with(Field::Move(1), 5.0);
    let Command::SetTransforms(moves) = op.command() else {
        panic!();
    };
    assert_eq!(moves[0].1.translation, Vec3::new(20.0, 5.0, 0.0));
}

#[test]
fn a_last_add_changes_its_body() {
    let op = LastOp::Add(body()).with(Field::Dimension(0), 2.5);
    assert_eq!(
        op.command(),
        Command::AddBodies(vec![Body {
            shape: Shape::Sphere { radius: 2.5 },
            ..body()
        }])
    );
    assert_eq!(op.rows().len(), 2);
}

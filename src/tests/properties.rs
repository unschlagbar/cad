use std::f64::consts::FRAC_PI_2;

use crate::app::properties::{LastOp, solid_command, solid_value, solid_with};
use crate::doc::{BodyId, Command, Feature, FeatureId, FeatureKind, Hole, Solid, Source, Space, TransformValue};
use crate::kernel::Shape;
use crate::math::{Transform, Vec3};
use crate::ui::Field;

const ID: FeatureId = FeatureId(3);

fn solid() -> Solid {
    Solid {
        source: Source::Shape(Shape::Sphere { radius: 1.0 }),
        transform: Transform::at(Vec3::new(1.0, 2.0, 3.0)),
    }
}

#[test]
fn a_rotation_field_sets_one_euler_angle() {
    let turned = solid_with(&solid(), Field::Rotation(2), FRAC_PI_2);
    assert!((solid_value(&turned, Field::Rotation(2)) - FRAC_PI_2).abs() < 1e-9);
    assert!(solid_value(&turned, Field::Rotation(0)).abs() < 1e-9);
    assert_eq!(turned.transform.translation, solid().transform.translation);
}

#[test]
fn a_dimension_edit_sets_the_shape() {
    let solid = solid();
    let edited = solid_with(&solid, Field::Dimension(0), 4.0);
    assert_eq!(
        solid_command(ID, &solid, &edited),
        Command::SetFeatures(vec![Feature { id: ID, kind: FeatureKind::Solid(edited.clone()) }])
    );
    let moved = solid_with(&solid, Field::Location(0), 7.0);
    let Command::SetTransforms(moves) = solid_command(ID, &solid, &moved) else {
        panic!();
    };
    assert_eq!(moves[0].1.translation, Vec3::new(7.0, 2.0, 3.0));
}

#[test]
fn a_last_move_changes_its_distance() {
    let op = LastOp::Transform {
        start: vec![(ID, Transform::IDENTITY)],
        pivot: Vec3::ZERO,
        space: Space::Global,
        value: TransformValue::Move(Vec3::X * 20.0),
    };
    assert_eq!(op.value(Field::Move(0)), 20.0);
    let op = op.with(Field::Move(1), 5.0).unwrap();
    let Command::SetTransforms(moves) = op.command() else {
        panic!();
    };
    assert_eq!(moves[0].1.translation, Vec3::new(20.0, 5.0, 0.0));
}

#[test]
fn a_last_add_changes_its_body() {
    let op = LastOp::Add { at: 1, id: ID, solid: solid() }.with(Field::Dimension(0), 2.5).unwrap();
    let bigger = Solid { source: Source::Shape(Shape::Sphere { radius: 2.5 }), ..solid() };
    assert_eq!(op.command(), Command::AddFeatures(vec![(1, Feature { id: ID, kind: FeatureKind::Solid(bigger) })]));
    assert_eq!(op.rows().len(), 2);
}

#[test]
fn a_last_hole_changes_its_diameter_and_depth() {
    let hole = Hole {
        at: Vec3::Z,
        normal: Vec3::Z,
        diameter: 0.5,
        depth: 3.0,
    };
    let target = BodyId(4);
    let op = LastOp::Hole { at: 2, id: ID, target, hole };
    assert_eq!(op.value(Field::Diameter), 0.5);
    let op = op.with(Field::Diameter, 5.0).unwrap().with(Field::Depth, 2.0).unwrap();
    let wider = Hole {
        diameter: 5.0,
        depth: 2.0,
        ..hole
    };
    let feature = Feature { id: ID, kind: FeatureKind::Hole { target, hole: wider } };
    assert_eq!(op.command(), Command::AddFeatures(vec![(2, feature)]));
    assert_eq!(op.rows().len(), 2);
}

#[test]
fn a_selection_fields_items_have_messages_of_their_own() {
    let [adjust, properties] = [crate::ui::adjust(), crate::ui::properties()];
    for (field, i) in [(Field::Regions, 0), (Field::Regions, 15), (Field::Axis, 3), (Field::Body, 15)] {
        let message = adjust.item_message(field, i);
        assert_eq!(adjust.item(message), Some((field, i)));
        assert_eq!(adjust.field(message), None, "an item is not its field");
        assert_eq!(properties.item(message), None, "nor another panel's");
    }
}

#[test]
fn typed_values_take_units_into_the_shown_unit() {
    use crate::render::{Display, Unit};
    use iron_oxide::ui::parse_number;
    let display = Display { unit: Unit::Cm, ..Display::default() };
    let length = Field::Diameter.units(&display);
    let cm = |text| parse_number(text, &length).unwrap();
    assert!((cm("1in") - 2.54).abs() < 1e-12);
    assert!((cm("2 + 5mm") - 2.5).abs() < 1e-12);
    assert!((Field::Diameter.model(cm("12mm/2"), &display) - 6.0).abs() < 1e-12);
    let angle = Field::Turn.units(&display);
    assert!((parse_number("1rad", &angle).unwrap() - 57.29577951308232).abs() < 1e-9);
    assert_eq!(parse_number("1mm", &Field::Factor(0).units(&display)), None);
}

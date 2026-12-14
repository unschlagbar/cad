use std::f64::consts::FRAC_PI_2;

use pyronyx::vk::{Extent2D, Offset2D, Rect2D};

use crate::app::tool_input::Keys;
use crate::app::transform::{Tool, TransformTool};
use crate::doc::{Command, FeatureId, Space, TransformValue, transformed};
use crate::math::{Quat, Transform, Vec3};
use crate::render::{OrbitCamera, Unit, ViewPreset};

const ID: FeatureId = FeatureId(7);

fn close(a: Vec3, b: Vec3) -> bool {
    (a - b).length() < 1e-9
}

/// The one transform `command` sets.
fn single(command: Command) -> Transform {
    match command {
        Command::SetTransforms(moves) => {
            assert_eq!(moves.len(), 1);
            assert_eq!(moves[0].0, ID);
            moves[0].1
        }
        command => panic!("not a transform: {command:?}"),
    }
}

fn quarter_turn_z() -> Quat {
    Quat::from_axis_angle(Vec3::Z, FRAC_PI_2)
}

#[test]
fn local_move_follows_the_body_axes() {
    let start = Transform {
        rotation: quarter_turn_z(),
        ..Transform::at(Vec3::new(1.0, 0.0, 0.0))
    };
    let value = TransformValue::Move(Vec3::X * 2.0);
    let global = single(transformed(
        &[(ID, start)],
        Vec3::ZERO,
        value,
        Space::Global,
    ));
    assert!(close(global.translation, Vec3::new(3.0, 0.0, 0.0)));
    let local = single(transformed(&[(ID, start)], Vec3::ZERO, value, Space::Local));
    assert!(close(local.translation, Vec3::new(1.0, 2.0, 0.0)));
}

#[test]
fn rotation_turns_around_the_pivot() {
    let start = Transform::at(Vec3::new(2.0, 0.0, 0.0));
    let pivot = Vec3::new(1.0, 0.0, 0.0);
    let value = TransformValue::Rotate {
        axis: Vec3::Z,
        angle: FRAC_PI_2,
    };
    let turned = single(transformed(&[(ID, start)], pivot, value, Space::Global));
    assert!(close(turned.translation, Vec3::new(1.0, 1.0, 0.0)));
    assert!(close(turned.rotation.rotate(Vec3::X), Vec3::Y));
}

#[test]
fn scale_moves_bodies_away_from_the_pivot() {
    let start = Transform::at(Vec3::new(2.0, 1.0, 0.0));
    let value = TransformValue::Scale(Vec3::new(2.0, 1.0, 1.0));
    let scaled = single(transformed(
        &[(ID, start)],
        Vec3::ZERO,
        value,
        Space::Global,
    ));
    assert!(close(scaled.translation, Vec3::new(4.0, 1.0, 0.0)));
    assert!(close(scaled.scale, Vec3::new(2.0, 1.0, 1.0)));
}

/// A body turned a quarter around Z has its own Y along the world X, so a
/// global X scale lands on its Y.
#[test]
fn global_scale_takes_the_nearest_body_axis() {
    let start = Transform {
        rotation: quarter_turn_z(),
        ..Transform::IDENTITY
    };
    let value = TransformValue::Scale(Vec3::new(3.0, 1.0, 1.0));
    let scaled = single(transformed(
        &[(ID, start)],
        Vec3::ZERO,
        value,
        Space::Global,
    ));
    assert!(close(scaled.scale, Vec3::new(1.0, 3.0, 1.0)));
}

#[test]
fn scale_never_reaches_zero() {
    let value = TransformValue::Scale(Vec3::new(0.0, -2.0, 1.0));
    let start = Transform::IDENTITY;
    let scaled = single(transformed(
        &[(ID, start)],
        Vec3::ZERO,
        value,
        Space::Global,
    ));
    assert!(scaled.scale.x > 0.0 && scaled.scale.y > 0.0);
}

fn viewport() -> Rect2D {
    Rect2D {
        offset: Offset2D { x: 300, y: 20 },
        extent: Extent2D {
            width: 1200,
            height: 800,
        },
    }
}

/// A tool on one body at the origin, seen from `view`, with the cursor 200
/// px right of the pivot.
fn tool(kind: Tool, view: ViewPreset) -> TransformTool {
    let mut camera = OrbitCamera::default();
    camera.look(view);
    let pivot = camera.project(viewport(), Vec3::ZERO).unwrap();
    let cursor = [pivot.x as f64 + 200.0, pivot.y as f64];
    let start = vec![(ID, Transform::IDENTITY)];
    TransformTool::new(
        kind,
        start,
        Vec3::ZERO,
        Quat::IDENTITY,
        camera,
        viewport(),
        cursor,
    )
}

fn update(tool: &mut TransformTool) -> TransformValue {
    tool.update(Keys::default(), Unit::Mm, 1.0);
    tool.value
}

#[test]
fn the_same_axis_key_cycles_global_local_none() {
    let mut tool = tool(Tool::Move, ViewPreset::Front);
    tool.constrain(0, false);
    assert_eq!(tool.constraint.unwrap().space, Space::Global);
    tool.constrain(0, false);
    assert_eq!(tool.constraint.unwrap().space, Space::Local);
    tool.constrain(0, false);
    assert_eq!(tool.constraint, None);
    tool.constrain(0, false);
    tool.constrain(1, true);
    assert_eq!(tool.constraint.map(|c| (c.axis, c.plane)), Some((1, true)));
}

#[test]
fn typed_values_are_in_the_display_unit() {
    let mut tool = tool(Tool::Move, ViewPreset::Front);
    tool.constrain(1, false);
    for c in "2,5".chars() {
        tool.typed.type_char(c);
    }
    tool.update(Keys::default(), Unit::Cm, 1.0);
    assert_eq!(tool.value, TransformValue::Move(Vec3::new(0.0, 25.0, 0.0)));
    tool.typed.type_char('-');
    tool.update(Keys::default(), Unit::Cm, 1.0);
    assert_eq!(tool.value, TransformValue::Move(Vec3::new(0.0, -25.0, 0.0)));
}

#[test]
fn typed_scale_with_a_plane_keeps_its_axis() {
    let mut tool = tool(Tool::Scale, ViewPreset::Front);
    tool.constrain(2, true);
    tool.typed.type_char('2');
    assert_eq!(
        update(&mut tool),
        TransformValue::Scale(Vec3::new(2.0, 2.0, 1.0))
    );
}

/// From the front, right on screen is +X and down is -Z.
#[test]
fn a_free_move_follows_the_cursor() {
    let mut tool = tool(Tool::Move, ViewPreset::Front);
    tool.motion(100.0, 50.0, Keys::default());
    let TransformValue::Move(delta) = update(&mut tool) else {
        panic!();
    };
    assert!(delta.x > 0.0 && delta.z < 0.0 && delta.y.abs() < 1e-9);
    assert!((delta.x + 2.0 * delta.z).abs() < 1e-9, "{delta:?}");
}

#[test]
fn an_axis_move_stays_on_its_axis() {
    let mut tool = tool(Tool::Move, ViewPreset::Front);
    tool.constrain(0, false);
    tool.motion(100.0, 80.0, Keys::default());
    let TransformValue::Move(delta) = update(&mut tool) else {
        panic!();
    };
    assert!(delta.x > 0.0 && delta.y == 0.0 && delta.z == 0.0);
}

#[test]
fn fine_motion_moves_a_tenth() {
    let mut coarse = tool(Tool::Move, ViewPreset::Front);
    coarse.motion(100.0, 0.0, Keys::default());
    let mut fine = tool(Tool::Move, ViewPreset::Front);
    fine.motion(
        1000.0,
        0.0,
        Keys {
            fine: true,
            snap: false,
        },
    );
    let (TransformValue::Move(a), TransformValue::Move(b)) =
        (update(&mut coarse), update(&mut fine))
    else {
        panic!();
    };
    assert!(close(a, b));
}

#[test]
fn snapped_moves_land_on_steps() {
    let mut tool = tool(Tool::Move, ViewPreset::Front);
    tool.constrain(0, false);
    tool.motion(123.0, 0.0, Keys::default());
    tool.update(
        Keys {
            snap: true,
            fine: false,
        },
        Unit::Mm,
        1.0,
    );
    let TransformValue::Move(delta) = tool.value else {
        panic!();
    };
    // Some power of ten divides the distance.
    let step = 10f64.powf(delta.x.abs().log10().floor());
    assert!(
        ((delta.x / step) - (delta.x / step).round()).abs() < 1e-9,
        "{delta:?}"
    );
}

/// Seen from the top, Z points at the viewer: a counter-clockwise turn of
/// the cursor on screen turns counter-clockwise around Z.
#[test]
fn a_turn_follows_the_cursor_around_the_pivot() {
    let mut tool = tool(Tool::Rotate, ViewPreset::Top);
    tool.constrain(2, false);
    // From right of the pivot to above it, a quarter counter-clockwise.
    tool.motion(-200.0, -200.0, Keys::default());
    let TransformValue::Rotate { axis, angle } = update(&mut tool) else {
        panic!();
    };
    assert_eq!(axis, Vec3::Z);
    assert!((angle - FRAC_PI_2).abs() < 1e-6, "{angle}");
}

#[test]
fn scale_compares_distances_to_the_pivot() {
    let mut tool = tool(Tool::Scale, ViewPreset::Front);
    tool.motion(200.0, 0.0, Keys::default());
    assert_eq!(update(&mut tool), TransformValue::Scale(Vec3::ONE * 2.0));
}

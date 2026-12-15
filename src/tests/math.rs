use std::f64::consts::FRAC_PI_2;

use crate::math::{Mat4, Quat, Transform, Vec3, closest_on_triangle};

fn close(a: Vec3, b: Vec3) -> bool {
    (a - b).length() < 1e-12
}

#[test]
fn look_at_puts_target_on_negative_z() {
    let view = Mat4::look_at(Vec3::new(3.0, 4.0, 5.0), Vec3::new(1.0, 1.0, 1.0), Vec3::Z);
    let [x, y, z, _] = view.transform(Vec3::new(1.0, 1.0, 1.0));
    let distance = Vec3::new(2.0, 3.0, 4.0).length();
    assert!(x.abs() < 1e-12 && y.abs() < 1e-12);
    assert!((z + distance).abs() < 1e-12);
}

#[test]
fn reverse_z_maps_near_to_one_and_far_toward_zero() {
    let proj = Mat4::perspective_reverse_z(1.0, 1.5, 0.1);
    let depth = |z: f64| {
        let [_, _, cz, cw] = proj.transform(Vec3::new(0.0, 0.0, z));
        cz / cw
    };
    assert!((depth(-0.1) - 1.0).abs() < 1e-12);
    assert!(depth(-1e6) < 1e-6);
    assert!(depth(-10.0) < depth(-1.0));
}

#[test]
fn mul_composes_left_after_right() {
    let a = Mat4::perspective_reverse_z(1.0, 1.0, 0.1);
    let b = Mat4::look_at(Vec3::new(0.0, -5.0, 2.0), Vec3::ZERO, Vec3::Z);
    let p = Vec3::new(0.3, 0.2, 0.1);
    let direct = {
        let v = b.transform(p);
        let v = Vec3::new(v[0], v[1], v[2]);
        a.transform(v)
    };
    let composed = (a * b).transform(p);
    for (d, c) in direct.iter().zip(composed) {
        assert!((d - c).abs() < 1e-12);
    }
}

#[test]
fn quat_rotates_counter_clockwise_around_its_axis() {
    let q = Quat::from_axis_angle(Vec3::Z, FRAC_PI_2);
    assert!(close(q.rotate(Vec3::X), Vec3::Y));
    assert!(close(q.rotate(Vec3::Z), Vec3::Z));
}

#[test]
fn quat_product_applies_right_first() {
    let a = Quat::from_axis_angle(Vec3::Z, FRAC_PI_2);
    let b = Quat::from_axis_angle(Vec3::X, FRAC_PI_2);
    let v = Vec3::new(0.3, -0.7, 1.1);
    assert!(close((a * b).rotate(v), a.rotate(b.rotate(v))));
}

#[test]
fn transform_matrix_scales_rotates_then_translates() {
    let t = Transform {
        translation: Vec3::new(1.0, 2.0, 3.0),
        rotation: Quat::from_axis_angle(Vec3::Z, FRAC_PI_2),
        scale: Vec3::new(2.0, 1.0, 1.0),
    };
    let [x, y, z, w] = t.matrix().transform(Vec3::X);
    assert_eq!(w, 1.0);
    assert!(close(Vec3::new(x, y, z), Vec3::new(1.0, 4.0, 3.0)));
}

#[test]
fn normal_axes_keep_normals_perpendicular_under_uneven_scale() {
    let t = Transform {
        scale: Vec3::new(3.0, 1.0, 0.5),
        rotation: Quat::from_axis_angle(Vec3::new(1.0, 1.0, 0.0).normalize(), 0.7),
        ..Transform::IDENTITY
    };
    let m = t.matrix();
    let [nx, ny, nz] = t.normal_axes();
    let tangent = Vec3::new(1.0, -1.0, 0.0);
    let normal = Vec3::new(1.0, 1.0, 2.0);
    let moved_normal = nx * normal.x + ny * normal.y + nz * normal.z;
    assert!(m.transform_vector(tangent).dot(moved_normal).abs() < 1e-12);
}

#[test]
fn inverse_undoes_the_matrix() {
    let view = Mat4::look_at(Vec3::new(3.0, -4.0, 2.0), Vec3::new(0.5, 0.0, 0.0), Vec3::Z);
    let m = Mat4::perspective_reverse_z(0.8, 1.6, 0.01) * view;
    let p = Vec3::new(0.3, -0.2, 0.7);
    let [x, y, z, w] = m.inverse().unwrap().transform({
        let [x, y, z, w] = m.transform(p);
        Vec3::new(x / w, y / w, z / w)
    });
    assert!(close(Vec3::new(x / w, y / w, z / w), p));
    assert!(
        Mat4::from_columns(Vec3::X, Vec3::X, Vec3::Z, Vec3::ZERO)
            .inverse()
            .is_none()
    );
}

#[test]
fn frustum_keeps_spheres_in_view_and_drops_others() {
    use crate::math::Frustum;
    let frustum = Frustum::from_clip(&Mat4::perspective_reverse_z(1.0, 1.0, 0.1));
    // The view looks down -Z.
    assert!(frustum.touches_sphere(Vec3::new(0.0, 0.0, -5.0), 0.1));
    assert!(!frustum.touches_sphere(Vec3::new(0.0, 0.0, 5.0), 0.1));
    assert!(!frustum.touches_sphere(Vec3::new(10.0, 0.0, -5.0), 1.0));
    // Just outside the right side, but reaching in.
    assert!(frustum.touches_sphere(Vec3::new(3.0, 0.0, -5.0), 1.0));
    assert!(frustum.touches_sphere(Vec3::new(0.0, 0.0, -1e9), 1.0));
}

#[test]
fn euler_angles_round_trip() {
    let angles = Vec3::new(0.3, -0.7, 2.1);
    let back = Quat::from_euler(angles).to_euler();
    assert!((back - angles).length() < 1e-9, "{back:?}");
    // X first, then Y, around the fixed axes: X turns to -Z.
    let turned = Quat::from_euler(Vec3::new(0.0, FRAC_PI_2, 0.0)).rotate(Vec3::X);
    assert!((turned - -Vec3::Z).length() < 1e-9);
}

#[test]
fn euler_angles_at_the_pole_give_the_same_rotation() {
    let q = Quat::from_euler(Vec3::new(0.4, FRAC_PI_2, 0.1));
    let again = Quat::from_euler(q.to_euler());
    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
        assert!((q.rotate(axis) - again.rotate(axis)).length() < 1e-6);
    }
}

#[test]
fn quat_between_turns_one_direction_onto_another() {
    let from = Vec3::Z;
    for to in [Vec3::new(1.0, 2.0, -0.5).normalize(), Vec3::Z, -Vec3::Z, -Vec3::X] {
        let q = Quat::between(from, to);
        assert!(close(q.rotate(from), to), "{to:?}");
    }
    assert_eq!(Quat::between(Vec3::Z, Vec3::Z), Quat::IDENTITY);
}

#[test]
fn closest_on_triangle_finds_each_region() {
    let triangle = [Vec3::ZERO, Vec3::X * 2.0, Vec3::Y * 2.0];
    let cases = [
        (Vec3::new(0.5, 0.5, 3.0), Vec3::new(0.5, 0.5, 0.0)),
        (Vec3::new(-1.0, -1.0, 0.0), Vec3::ZERO),
        (Vec3::new(3.0, -1.0, 1.0), Vec3::X * 2.0),
        (Vec3::new(1.0, -1.0, 0.0), Vec3::X),
        (Vec3::new(-1.0, 1.0, 0.0), Vec3::Y),
        (Vec3::new(2.0, 2.0, 0.0), Vec3::new(1.0, 1.0, 0.0)),
    ];
    for (p, nearest) in cases {
        assert!(close(closest_on_triangle(p, triangle), nearest), "{p:?}");
    }
}

#[test]
fn a_frame_placed_on_another_and_seen_from_it_again_is_itself() {
    let on = Transform { translation: Vec3::new(3.0, -1.0, 2.0), rotation: Quat::from_axis_angle(Vec3::new(1.0, 2.0, 2.0).normalize(), 0.8), scale: Vec3::ONE };
    let inner = Transform { translation: Vec3::new(0.5, 4.0, -2.0), rotation: Quat::from_axis_angle(Vec3::Z, 0.3), scale: Vec3::new(2.0, 1.0, 1.0) };
    let placed = on.place(&inner);
    let p = Vec3::new(1.0, 2.0, 3.0);
    assert!(close(placed.matrix().transform_point(p), on.matrix().transform_point(inner.matrix().transform_point(p))));
    let back = placed.relative_to(&on);
    assert!(close(back.translation, inner.translation));
    assert!(close(back.rotation.rotate(Vec3::X), inner.rotation.rotate(Vec3::X)));
    assert_eq!(back.scale, inner.scale);
}

#[test]
fn a_turn_along_an_axis_keeps_that_axis_exactly() {
    let half = Quat::between(Vec3::Z, -Vec3::Z);
    assert_eq!(half.w, 0.0);
    // A turn around Z after it: Z stays exactly upside down, and X and Y
    // exactly level.
    let turned = Quat::from_axis_angle(-Vec3::Z, 0.7) * half;
    let [x, y, z] = turned.axes();
    assert_eq!(z, -Vec3::Z);
    assert_eq!([x.z, y.z], [0.0, 0.0]);
    let quarter = Quat::from_axis_angle(Vec3::Y, FRAC_PI_2);
    let [x, _, z] = quarter.axes();
    assert_eq!([x, z], [-Vec3::Z, Vec3::X]);
}

use crate::math::{Mat4, Vec3};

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

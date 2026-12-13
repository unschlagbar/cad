use crate::kernel::Surface;
use crate::kernel::section::{Section, plane_section};
use crate::math::{Quat, Transform, Vec3};

fn close(a: Vec3, b: Vec3) -> bool {
    (a - b).length() < 1e-9
}

#[test]
fn a_plane_across_and_an_upright_cylinder_cross_the_plane_in_a_line_and_a_circle() {
    let side = Surface::Plane { origin: Vec3::new(5.0, 0.0, 0.0), normal: Vec3::X };
    let [Section::Line { point, direction }] = plane_section(&side, Vec3::ZERO, Vec3::new(0.0, 0.0, 2.0), Vec3::Z)[..] else { panic!() };
    assert!((point.x - 5.0).abs() < 1e-12 && (point.z - 2.0).abs() < 1e-12 && direction.dot(Vec3::Y).abs() > 1.0 - 1e-12);
    // A parallel plane does not cross it.
    assert!(plane_section(&Surface::Plane { origin: Vec3::Z, normal: Vec3::Z }, Vec3::Z, Vec3::ZERO, Vec3::Z).is_empty());

    // A cylinder of radius 3 around an upright axis through (1, 2), moved and turned about it.
    let placed = Transform { translation: Vec3::new(1.0, 2.0, 0.0), rotation: Quat::from_axis_angle(Vec3::Z, 0.7), scale: Vec3::ONE };
    let cylinder = Surface::Cylinder { origin: Vec3::ZERO, normals: Surface::UNPLACED }.placed(&placed);
    let [Section::Circle { center, radius }] = plane_section(&cylinder, Vec3::new(4.0, 2.0, 1.0), Vec3::new(0.0, 0.0, 5.0), Vec3::Z)[..] else {
        panic!()
    };
    assert!(close(center, Vec3::new(1.0, 2.0, 5.0)) && (radius - 3.0).abs() < 1e-12);
    // Lying along the plane at height 1 below it: two lines.
    let lying = Surface::Cylinder { origin: Vec3::ZERO, normals: [Vec3::Y, Vec3::Z, Vec3::X] };
    let lines = plane_section(&lying, Vec3::new(0.0, 0.0, 3.0), Vec3::new(0.0, 0.0, 1.0), Vec3::Z);
    assert_eq!(lines.len(), 2);
    for line in lines {
        let Section::Line { point, .. } = line else { panic!() };
        assert!((point.y.abs() - 8f64.sqrt()).abs() < 1e-12, "{point:?}");
    }
}

#[test]
fn a_sphere_and_an_upright_cone_cross_the_plane_in_circles_and_a_stretched_one_in_nothing() {
    let sphere = Surface::Sphere { center: Vec3::ZERO, normals: Surface::UNPLACED };
    let [Section::Circle { center, radius }] = plane_section(&sphere, Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, 0.0, 3.0), Vec3::Z)[..] else {
        panic!()
    };
    assert!(close(center, Vec3::new(0.0, 0.0, 3.0)) && (radius - 4.0).abs() < 1e-12);
    assert!(plane_section(&sphere, Vec3::new(0.0, 5.0, 0.0), Vec3::new(0.0, 0.0, 6.0), Vec3::Z).is_empty());
    let cone = Surface::Cone { apex: Vec3::ZERO, normals: Surface::UNPLACED, slope: 0.5 };
    let [Section::Circle { radius, .. }] = plane_section(&cone, Vec3::new(1.0, 0.0, 2.0), Vec3::new(0.0, 0.0, -4.0), Vec3::Z)[..] else {
        panic!()
    };
    assert!((radius - 2.0).abs() < 1e-12);
    // An ellipsoid's crossing is no circle.
    let stretched = Surface::Sphere { center: Vec3::ZERO, normals: [Vec3::X, Vec3::Y * 0.5, Vec3::Z] };
    assert!(plane_section(&stretched, Vec3::X, Vec3::ZERO, Vec3::Z).is_empty());
}

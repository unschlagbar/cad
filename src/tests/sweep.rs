use std::collections::HashSet;
use std::f64::consts::{PI, TAU};

use super::boolean::volume;
use crate::kernel::boolean::{Op, Operand, boolean};
use crate::kernel::sweep::{Origin, RevolveError, Swept, extrude, revolve};
use crate::kernel::mesh_index::MeshIndex;
use crate::kernel::region::{Curve, Region, regions};
use crate::kernel::soup::check;
use crate::kernel::{DEFAULT_TOLERANCE, Mesh, Shape, Surface};
use crate::math::Vec3;

fn rectangle(tag: u32, x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<(u32, Curve)> {
    let line = |from, to| Curve::Line { from, to };
    vec![
        (tag, line([x0, y0], [x1, y0])),
        (tag + 1, line([x1, y0], [x1, y1])),
        (tag + 2, line([x1, y1], [x0, y1])),
        (tag + 3, line([x0, y1], [x0, y0])),
    ]
}

fn only(curves: &[(u32, Curve)]) -> Region {
    let mut found = regions(curves);
    assert_eq!(found.len(), 1);
    found.pop().unwrap()
}

/// A solid by the export's check, each face facing out of it.
fn assert_solid(mesh: &Mesh) {
    let triangles: Vec<[u32; 3]> = mesh.triangles.iter().map(|t| t.points).collect();
    let found = check(&mesh.points, &triangles);
    assert!(found.solid(), "{found:?}");
    for (t, triangle) in mesh.triangles.iter().enumerate() {
        let [a, b, c] = mesh.corners(t as u32);
        let normal = (b - a).cross(c - a);
        let outward = mesh.faces[triangle.face as usize].normal_at((a + b + c) * (1.0 / 3.0)).unwrap();
        assert!(normal.dot(outward) > 0.0, "triangle {t} faces into its face");
    }
}

/// The volume of a region swept by `height`, its arcs within the tolerance
/// of their circles along their length.
fn assert_volume(extruded: &Swept, area: f64, arcs: f64, height: f64) {
    let v = volume(&extruded.mesh);
    let off = arcs * DEFAULT_TOLERANCE * height;
    assert!((v - area * height).abs() <= off, "{v} for {}", area * height);
}

#[test]
fn a_plate_with_a_hole() {
    let mut curves = rectangle(0, 0.0, 0.0, 10.0, 6.0);
    curves.push((4, Curve::Circle { center: [4.0, 3.0], radius: 1.5 }));
    let plate = regions(&curves).into_iter().find(|r| !r.holes.is_empty()).unwrap();
    let extruded = extrude(&plate, -1.0, 2.0, DEFAULT_TOLERANCE);
    assert_solid(&extruded.mesh);
    assert_volume(&extruded, 60.0 - 2.25 * PI, 3.0 * PI, 3.0);
    let sides: Vec<Origin> = (0..5).map(Origin::Side).collect();
    assert_eq!(extruded.origins[..2], [Origin::Start, Origin::End]);
    assert!(sides.iter().all(|s| extruded.origins.contains(s)));
    assert_eq!(extruded.origins.len(), 7);
    let hole = extruded.origins.iter().position(|&o| o == Origin::Side(4)).unwrap();
    assert!(extruded.mesh.faces[hole].reversed);
}

#[test]
fn a_slot_of_lines_and_arcs() {
    let slot = only(&[
        (0, Curve::Line { from: [0.0, -1.0], to: [4.0, -1.0] }),
        (1, Curve::Arc { center: [4.0, 0.0], radius: 1.0, start: -PI / 2.0, sweep: PI }),
        (2, Curve::Line { from: [4.0, 1.0], to: [0.0, 1.0] }),
        (3, Curve::Arc { center: [0.0, 0.0], radius: 1.0, start: PI / 2.0, sweep: PI }),
    ]);
    let extruded = extrude(&slot, 0.0, 5.0, DEFAULT_TOLERANCE);
    assert_solid(&extruded.mesh);
    assert_volume(&extruded, 8.0 + PI, 2.0 * PI, 5.0);
    // The two arcs are the two cylinder faces.
    assert_eq!(extruded.mesh.faces.len(), 6);
}

#[test]
fn an_extruded_circle_has_the_cylinders_points() {
    let disc = only(&[(0, Curve::Circle { center: [0.0, 0.0], radius: 2.0 })]);
    let extruded = extrude(&disc, -1.5, 1.5, DEFAULT_TOLERANCE);
    assert_solid(&extruded.mesh);
    let cylinder = Shape::Cylinder { radius: 2.0, height: 3.0 }.mesh(DEFAULT_TOLERANCE);
    let bits = |p: &Vec3| p.to_array().map(f64::to_bits);
    let mut ours: Vec<[u64; 3]> = extruded.mesh.points.iter().map(bits).collect();
    let mut theirs: Vec<[u64; 3]> = cylinder.points.iter().filter(|p| p.x != 0.0 || p.y != 0.0).map(bits).collect();
    ours.sort_unstable();
    theirs.sort_unstable();
    assert_eq!(ours, theirs);
}

#[test]
fn a_pin_shares_the_points_of_its_hole() {
    let center = [3.0, 2.0];
    let mut curves = rectangle(0, 0.0, 0.0, 8.0, 5.0);
    curves.push((4, Curve::Circle { center, radius: 1.0 }));
    let found = regions(&curves);
    let plate = extrude(found.iter().find(|r| !r.holes.is_empty()).unwrap(), 0.0, 2.0, DEFAULT_TOLERANCE).mesh;
    let pin = extrude(found.iter().find(|r| r.holes.is_empty()).unwrap(), 0.0, 2.0, DEFAULT_TOLERANCE).mesh;
    let bits = |p: &Vec3| p.to_array().map(f64::to_bits);
    let on_plate: HashSet<[u64; 3]> = plate.points.iter().map(bits).collect();
    assert!(pin.points.iter().all(|p| on_plate.contains(&bits(p))));

    // Half of the same circle from another sketch: all but its ends are the hole's points.
    let (s, c) = 0.3f64.sin_cos();
    let half = only(&[
        (0, Curve::Arc { center, radius: 1.0, start: 0.3, sweep: PI }),
        (1, Curve::Line { from: [center[0] - c, center[1] - s], to: [center[0] + c, center[1] + s] }),
    ]);
    let half = extrude(&half, 0.0, 2.0, DEFAULT_TOLERANCE).mesh;
    assert_solid(&half);
    let elsewhere = half.points.iter().filter(|p| !on_plate.contains(&bits(p))).count();
    assert_eq!(elsewhere, 4);

    // The pin fills the hole exactly.
    let (ip, ii) = (MeshIndex::new(&plate), MeshIndex::new(&pin));
    let filled = boolean(Operand { mesh: &plate, index: &ip }, Operand { mesh: &pin, index: &ii }, Op::Union).unwrap();
    assert!((volume(&filled) - 80.0).abs() < 1e-9, "{}", volume(&filled));
    assert_eq!(filled.faces.len(), plate.faces.len() + pin.faces.len());
}

#[test]
fn a_crescent_of_circles_touching_inside() {
    let found = regions(&[
        (0, Curve::Circle { center: [0.0, 0.0], radius: 2.0 }),
        (1, Curve::Circle { center: [1.0, 0.0], radius: 1.0 }),
    ]);
    for region in &found {
        assert_solid(&extrude(region, 0.0, 1.0, DEFAULT_TOLERANCE).mesh);
    }
}

const Y_AXIS: ([f64; 2], [f64; 2]) = ([0.0, 0.0], [0.0, 1.0]);

fn assert_near(swept: &Swept, expected: f64) {
    let v = volume(&swept.mesh);
    assert!((v - expected).abs() <= expected * 0.005, "{v} against {expected}");
}

fn surfaces(swept: &Swept) -> Vec<&'static str> {
    swept
        .mesh
        .faces
        .iter()
        .map(|f| match f.surface {
            Surface::Plane { .. } => "plane",
            Surface::Cylinder { .. } => "cylinder",
            Surface::Sphere { .. } => "sphere",
            Surface::Cone { .. } => "cone",
            Surface::Torus { .. } => "torus",
            Surface::Freeform => "freeform",
        })
        .collect()
}

#[test]
fn a_rectangle_turned_round_is_a_tube() {
    for x in [1.0, -3.0] {
        let tube = revolve(&only(&rectangle(0, x, 0.0, x + 2.0, 2.0)), Y_AXIS, TAU, DEFAULT_TOLERANCE).unwrap();
        assert_solid(&tube.mesh);
        assert_near(&tube, 16.0 * PI);
        assert!(tube.origins.iter().all(|o| matches!(o, Origin::Side(_))));
        let mut kinds = surfaces(&tube);
        kinds.sort_unstable();
        assert_eq!(kinds, ["cylinder", "cylinder", "plane", "plane"]);
    }
}

#[test]
fn a_rectangle_on_the_axis_turns_into_a_cylinder() {
    let cylinder = revolve(&only(&rectangle(0, 0.0, 0.0, 2.0, 3.0)), Y_AXIS, TAU, DEFAULT_TOLERANCE).unwrap();
    assert_solid(&cylinder.mesh);
    assert_near(&cylinder, 12.0 * PI);
    // The side on the axis sweeps nothing.
    assert!(!cylinder.origins.contains(&Origin::Side(3)));
}

#[test]
fn round_profiles_turn_into_spheres_cones_and_tori() {
    let half_disc = only(&[
        (0, Curve::Arc { center: [0.0, 0.0], radius: 2.0, start: -PI / 2.0, sweep: PI }),
        (1, Curve::Line { from: [0.0, 2.0], to: [0.0, -2.0] }),
    ]);
    let sphere = revolve(&half_disc, Y_AXIS, TAU, DEFAULT_TOLERANCE).unwrap();
    assert_solid(&sphere.mesh);
    assert_near(&sphere, 32.0 / 3.0 * PI);
    assert_eq!(surfaces(&sphere), ["sphere"]);

    let triangle = only(&[
        (0, Curve::Line { from: [0.0, 0.0], to: [2.0, 0.0] }),
        (1, Curve::Line { from: [2.0, 0.0], to: [0.0, 3.0] }),
        (2, Curve::Line { from: [0.0, 3.0], to: [0.0, 0.0] }),
    ]);
    let cone = revolve(&triangle, Y_AXIS, TAU, DEFAULT_TOLERANCE).unwrap();
    assert_solid(&cone.mesh);
    assert_near(&cone, 4.0 * PI);
    assert_eq!(surfaces(&cone), ["plane", "cone"]);

    let ring = only(&[(0, Curve::Circle { center: [3.0, 1.0], radius: 1.0 })]);
    let torus = revolve(&ring, Y_AXIS, TAU, DEFAULT_TOLERANCE).unwrap();
    assert_solid(&torus.mesh);
    assert_near(&torus, 6.0 * PI * PI);
    assert_eq!(surfaces(&torus), ["torus"]);

    // An arc whose centre lies across the axis bulges toward it.
    let (s, c) = 0.5f64.sin_cos();
    let lens = only(&[
        (0, Curve::Arc { center: [-1.0, 0.0], radius: 2.0, start: -0.5, sweep: 1.0 }),
        (1, Curve::Line { from: [-1.0 + 2.0 * c, 2.0 * s], to: [-1.0 + 2.0 * c, -2.0 * s] }),
    ]);
    let swept = revolve(&lens, Y_AXIS, TAU, DEFAULT_TOLERANCE).unwrap();
    assert_solid(&swept.mesh);
}

#[test]
fn a_quarter_turn_has_caps() {
    let quarter = revolve(&only(&rectangle(0, 1.0, 0.0, 3.0, 2.0)), Y_AXIS, TAU / 4.0, DEFAULT_TOLERANCE).unwrap();
    assert_solid(&quarter.mesh);
    assert_near(&quarter, 4.0 * PI);
    assert_eq!(quarter.origins[..2], [Origin::Start, Origin::End]);
    // A sliver of a turn, less than a step of the grid.
    let sliver = revolve(&only(&rectangle(0, 1.0, 0.0, 3.0, 2.0)), Y_AXIS, 1e-3, DEFAULT_TOLERANCE).unwrap();
    assert_solid(&sliver.mesh);
}

#[test]
fn a_region_across_the_axis_is_refused() {
    let across = only(&rectangle(0, -1.0, 0.0, 1.0, 1.0));
    assert_eq!(revolve(&across, Y_AXIS, TAU, DEFAULT_TOLERANCE).err(), Some(RevolveError::CrossesAxis));
}

#[test]
fn a_hole_nearly_touching_its_outline() {
    // Within a chord's depth of the outer circle, between two of its points.
    let beta = PI / 72.0;
    let (s, c) = beta.sin_cos();
    let found = regions(&[
        (0, Curve::Circle { center: [0.0, 0.0], radius: 5.0 }),
        (1, Curve::Circle { center: [3.9999 * c, 3.9999 * s], radius: 1.0 }),
    ]);
    let ring = found.iter().find(|r| !r.holes.is_empty()).unwrap();
    let swept = extrude(ring, 0.0, 1.0, DEFAULT_TOLERANCE);
    assert_solid(&swept.mesh);
    assert_volume(&swept, 24.0 * PI, 12.0 * PI, 1.0);
}

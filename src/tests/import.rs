use std::f64::consts::PI;

use crate::kernel::import::{Report, import};
use crate::kernel::self_intersect::self_intersections;
use crate::kernel::{DEFAULT_TOLERANCE, Mesh, Shape, Surface};
use crate::math::{Transform, Vec3};
use crate::tests::boolean::volume;

const ANGLE: f64 = PI / 6.0;

/// A mesh as a file holds it: each triangle with points of its own.
fn soup(mesh: &Mesh) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let points = mesh.triangles.iter().flat_map(|t| t.points.map(|p| mesh.points[p as usize])).collect();
    let triangles = (0..mesh.triangles.len() as u32).map(|t| [3 * t, 3 * t + 1, 3 * t + 2]).collect();
    (points, triangles)
}

/// Several meshes as one file holds them.
fn soups(meshes: &[Mesh]) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let (mut points, mut triangles) = (Vec::new(), Vec::new());
    for mesh in meshes {
        let (more, more_triangles) = soup(mesh);
        let offset = points.len() as u32;
        points.extend(more);
        triangles.extend(more_triangles.iter().map(|t| t.map(|p| p + offset)));
    }
    (points, triangles)
}

fn cube(edge: f64, at: Vec3) -> Mesh {
    Shape::Box { size: Vec3::ONE * edge }.mesh(DEFAULT_TOLERANCE).placed(&Transform::at(at))
}

#[test]
fn a_box_is_welded_into_six_planes() {
    let (points, triangles) = soup(&cube(2.0, Vec3::ZERO));
    let (mesh, report) = import(&points, &triangles, ANGLE);
    assert_eq!(report, Report { welded: 36 - 8, ..Report::default() });
    assert!(report.solid());
    assert_eq!(mesh.points.len(), 8);
    assert_eq!(mesh.faces.len(), 6);
    assert!(mesh.faces.iter().all(|f| matches!(f.surface, Surface::Plane { .. })));
    assert_eq!((mesh.edges.len(), mesh.vertices.len()), (12, 8));
    assert!((volume(&mesh) - 8.0).abs() < 1e-12);
}

#[test]
fn triangles_turn_to_face_outward() {
    let (points, mut triangles) = soup(&cube(2.0, Vec3::ZERO));
    for t in triangles.iter_mut().step_by(3) {
        t.swap(0, 1);
    }
    let (mesh, report) = import(&points, &triangles, ANGLE);
    assert_eq!(report.flipped, 4);
    assert!((volume(&mesh) - 8.0).abs() < 1e-12);

    // Inside out as a whole.
    for t in triangles.iter_mut() {
        t.swap(0, 1);
    }
    let (mesh, report) = import(&points, &triangles, ANGLE);
    assert_eq!(report.flipped, 8);
    assert!((volume(&mesh) - 8.0).abs() < 1e-12);
}

#[test]
fn a_cavity_faces_inward() {
    let (points, triangles) = soups(&[cube(4.0, Vec3::ZERO), cube(2.0, Vec3::new(0.5, 0.0, 0.0))]);
    let (mesh, report) = import(&points, &triangles, ANGLE);
    assert_eq!(report.flipped, 12);
    assert!(report.solid());
    assert!((volume(&mesh) - (64.0 - 8.0)).abs() < 1e-12);
    // Two bodies apart both face outward.
    let (points, triangles) = soups(&[cube(2.0, Vec3::ZERO), cube(2.0, Vec3::new(5.0, 0.0, 0.0))]);
    let (mesh, report) = import(&points, &triangles, ANGLE);
    assert_eq!(report.flipped, 0);
    assert!((volume(&mesh) - 16.0).abs() < 1e-12);
}

#[test]
fn degenerate_and_doubled_triangles_are_dropped() {
    let (mut points, mut triangles) = soup(&cube(2.0, Vec3::ZERO));
    let n = points.len() as u32;
    points.extend([Vec3::ZERO, Vec3::X, Vec3::X * 2.0, Vec3::new(f64::NAN, 0.0, 0.0)]);
    triangles.push([n, n + 1, n + 2]);
    triangles.push([n, n, n + 1]);
    triangles.push([n, n + 1, n + 3]);
    triangles.push(triangles[0]);
    // A fin: a triangle and its reverse.
    let fin = [n, n + 1, 0];
    triangles.extend([fin, [fin[0], fin[2], fin[1]]]);
    let (mesh, report) = import(&points, &triangles, ANGLE);
    assert_eq!(report.dropped, 6);
    assert!(report.solid());
    assert_eq!(mesh.triangles.len(), 12);
}

#[test]
fn small_holes_are_closed() {
    let (points, triangles) = soup(&cube(2.0, Vec3::ZERO));
    // One triangle missing, and one face of two.
    for missing in [&[0][..], &[0, 1]] {
        let kept: Vec<_> = (0..triangles.len()).filter(|t| !missing.contains(t)).map(|t| triangles[t]).collect();
        let (mesh, report) = import(&points, &kept, ANGLE);
        assert_eq!(report.holes_closed, 1);
        assert!(report.solid(), "{report:?}");
        assert!((volume(&mesh) - 8.0).abs() < 1e-12);
    }
}

#[test]
fn a_large_hole_stays_open() {
    // About 100 segments around.
    let sphere = Shape::Sphere { radius: 1.0 }.mesh(0.001);
    let (points, triangles) = soup(&sphere);
    // The triangles around the top pole: a ring of sides open.
    let top = |t: &[u32; 3]| t.iter().any(|&p| points[p as usize].z > 0.95);
    let kept: Vec<_> = triangles.iter().filter(|t| !top(t)).copied().collect();
    let (_, report) = import(&points, &kept, ANGLE);
    assert_eq!(report.holes_closed, 0);
    assert!(report.open_edges > 90);
    assert!(!report.solid());
}

#[test]
fn edges_of_more_than_two_triangles_are_reported() {
    // Two cubes sharing one edge.
    let (points, triangles) = soups(&[cube(2.0, Vec3::ZERO), cube(2.0, Vec3::new(2.0, 2.0, 0.0))]);
    let (_, report) = import(&points, &triangles, ANGLE);
    assert_eq!(report.non_manifold_edges, 1);
    assert!(!report.solid());
}

#[test]
fn smooth_surfaces_become_one_freeform_face() {
    let cylinder = Shape::Cylinder { radius: 1.0, height: 2.0 }.mesh(DEFAULT_TOLERANCE);
    let (points, triangles) = soup(&cylinder);
    let (mesh, report) = import(&points, &triangles, ANGLE);
    assert!(report.solid());
    // The side, then the caps, in the order their first triangles come.
    let kinds: Vec<bool> = mesh.faces.iter().map(|f| matches!(f.surface, Surface::Plane { .. })).collect();
    assert_eq!(kinds, [false, true, true]);
    assert!(matches!(mesh.faces[0].surface, Surface::Freeform));
    assert_eq!(mesh.edges.len(), 2);
}

#[test]
fn an_open_shell_inside_out_closes_facing_outward() {
    let (points, mut triangles) = soup(&cube(2.0, Vec3::ZERO));
    for t in triangles.iter_mut() {
        t.swap(0, 1);
    }
    triangles.remove(0);
    let (mesh, report) = import(&points, &triangles, ANGLE);
    assert_eq!((report.holes_closed, report.flipped), (1, 11));
    assert!(report.solid());
    assert!((volume(&mesh) - 8.0).abs() < 1e-12);
}

/// The welded triangles of a mesh, as `self_intersections` takes them.
fn welded(mesh: &Mesh) -> Vec<[u32; 3]> {
    mesh.triangles.iter().map(|t| t.points).collect()
}

#[test]
fn shells_that_cross_are_united() {
    let (points, triangles) = soups(&[cube(2.0, Vec3::ZERO), cube(2.0, Vec3::ONE)]);
    let (mesh, report) = import(&points, &triangles, ANGLE);
    assert!(report.crossings > 0);
    assert_eq!((report.united, report.crossings_left), (2, 0));
    assert!(report.solid(), "{report:?}");
    assert!((volume(&mesh) - 15.0).abs() < 1e-9);
    assert!(self_intersections(&mesh.points, &welded(&mesh)).is_empty());
}

#[test]
fn a_cavity_in_crossing_shells_faces_inward() {
    let meshes = [cube(4.0, Vec3::ZERO), cube(4.0, Vec3::X), cube(1.0, Vec3::new(0.5, 0.0, 0.0))];
    let (points, triangles) = soups(&meshes);
    let (mesh, report) = import(&points, &triangles, ANGLE);
    assert_eq!(report.united, 2);
    assert!(report.solid(), "{report:?}");
    assert!((volume(&mesh) - (80.0 - 1.0)).abs() < 1e-9);
}

#[test]
fn a_shell_crossing_itself_is_reported() {
    // A corner pushed through the opposite face.
    let (mut points, triangles) = soup(&cube(2.0, Vec3::ZERO));
    for p in points.iter_mut().filter(|p| **p == Vec3::ONE) {
        *p = Vec3::new(0.8, 0.8, -1.5);
    }
    let (_, report) = import(&points, &triangles, ANGLE);
    assert!(report.crossings_left > 0);
    assert_eq!(report.united, 0);
    assert!(!report.solid());
}

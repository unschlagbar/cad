use crate::kernel::soup::{Check, check};
use crate::kernel::{DEFAULT_TOLERANCE, Mesh, Shape};
use crate::math::{Transform, Vec3};

fn cube(at: Vec3) -> Mesh {
    Shape::Box { size: Vec3::ONE }.mesh(DEFAULT_TOLERANCE).placed(&Transform::at(at))
}

fn triangles(mesh: &Mesh) -> Vec<[u32; 3]> {
    mesh.triangles.iter().map(|t| t.points).collect()
}

#[test]
fn a_closed_box_is_a_solid() {
    let mesh = cube(Vec3::ZERO);
    assert!(check(&mesh.points, &triangles(&mesh)).solid());
}

#[test]
fn a_turned_triangle_faces_apart_at_its_three_sides() {
    let mesh = cube(Vec3::ZERO);
    let mut tris = triangles(&mesh);
    tris[0].swap(1, 2);
    assert_eq!(check(&mesh.points, &tris), Check { misoriented_edges: 3, ..Check::default() });
}

#[test]
fn a_missing_triangle_leaves_three_open_edges() {
    let mesh = cube(Vec3::ZERO);
    let tris = triangles(&mesh)[1..].to_vec();
    assert_eq!(check(&mesh.points, &tris), Check { open_edges: 3, ..Check::default() });
}

#[test]
fn boxes_that_overlap_cross() {
    let [a, b] = [Vec3::ZERO, Vec3::ONE * 0.5].map(cube);
    let mut points = a.points.clone();
    let mut tris = triangles(&a);
    let offset = points.len() as u32;
    points.extend(&b.points);
    tris.extend(triangles(&b).iter().map(|t| t.map(|p| p + offset)));
    let found = check(&points, &tris);
    assert!(found.crossings > 0);
    assert_eq!(Check { crossings: 0, ..found }, Check::default());
}

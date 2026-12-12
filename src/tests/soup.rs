use crate::kernel::self_intersect::self_intersections;
use crate::kernel::soup::{Check, check, rounding_unit, separate, untip};
use crate::kernel::{DEFAULT_TOLERANCE, Mesh, Shape, Triangle};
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

/// A triangle whose third point lies within rounding of its long side, and
/// its neighbour across that side.
fn flat_pair(faces: [u32; 2]) -> (Vec<Vec3>, Vec<Triangle>) {
    let points = vec![Vec3::ZERO, Vec3::X * 2.0, Vec3::new(1.0, 1e-16, 0.0), Vec3::new(1.0, -1.0, 0.0)];
    let triangles = vec![
        Triangle { points: [0, 1, 2], face: faces[0] },
        Triangle { points: [1, 0, 3], face: faces[1] },
    ];
    (points, triangles)
}

#[test]
fn a_flat_triangle_flips_its_long_side() {
    let (points, mut triangles) = flat_pair([0, 0]);
    assert_eq!(untip(&points, &mut triangles, rounding_unit(&points, f64::EPSILON)), 1);
    let joined = |t: &Triangle| t.points.contains(&2) && t.points.contains(&3);
    assert!(triangles.iter().all(joined), "the flip joins the third point to the neighbour's");
    for t in &triangles {
        let [a, b, c] = t.points.map(|p| points[p as usize]);
        assert!((b - a).cross(c - a).z > 0.0, "{t:?} faces the way the pair did");
    }
}

#[test]
fn a_flat_triangle_keeps_a_neighbour_of_another_face() {
    let (points, mut triangles) = flat_pair([0, 1]);
    let before: Vec<[u32; 3]> = triangles.iter().map(|t| t.points).collect();
    assert_eq!(untip(&points, &mut triangles, rounding_unit(&points, f64::EPSILON)), 0);
    assert_eq!(triangles.iter().map(|t| t.points).collect::<Vec<_>>(), before);
}

#[test]
fn a_triangle_above_the_rounding_is_not_flat() {
    let (mut points, mut triangles) = flat_pair([0, 0]);
    points[2].y = 1e-9;
    assert_eq!(untip(&points, &mut triangles, rounding_unit(&points, f64::EPSILON)), 0);
}

fn f32_steps(x: f64) -> [f64; 2] {
    let x = x as f32;
    [x.next_down(), x.next_up()].map(f64::from)
}

/// A tilted triangle and one whose corner lies half an f32 step under it:
/// one step up, it lies above.
fn poking(depth_in_steps: f64) -> Vec<Vec3> {
    let step = f64::powi(2.0, -23);
    vec![
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(1.0, 0.0, 1.0),
        Vec3::new(0.0, 1.0, 1.0 + 2.0 * step),
        Vec3::new(0.25, 0.25, 1.0 + step / 2.0 - depth_in_steps * step),
        Vec3::new(0.5, 0.25, 2.0),
        Vec3::new(0.25, 0.5, 2.0),
    ]
}

#[test]
fn triangles_crossing_by_less_than_a_step_are_moved_apart() {
    let triangles = [[0, 1, 2], [3, 4, 5]];
    let mut points = poking(0.5);
    assert_eq!(self_intersections(&points, &triangles).len(), 1);
    let before = points.clone();
    assert_eq!(separate(&mut points, &triangles, f32_steps), 0);
    assert!(self_intersections(&points, &triangles).is_empty());
    let moved: Vec<usize> = (0..points.len()).filter(|&p| points[p] != before[p]).collect();
    assert_eq!(moved.len(), 1, "{moved:?}");
}

#[test]
fn a_deeper_crossing_stays_and_nothing_moves() {
    let triangles = [[0, 1, 2], [3, 4, 5]];
    let mut points = poking(4.0);
    let before = points.clone();
    assert_eq!(separate(&mut points, &triangles, f32_steps), 1);
    assert_eq!(points, before);
}

use crate::kernel::self_intersect::self_intersections;
use crate::kernel::{DEFAULT_TOLERANCE, Shape};
use crate::math::{Transform, Vec3};

const P: [Vec3; 4] = [
    Vec3::new(0.0, 0.0, 0.0),
    Vec3::new(2.0, 0.0, 0.0),
    Vec3::new(0.0, 2.0, 0.0),
    Vec3::new(2.0, 2.0, 0.0),
];

#[test]
fn closed_primitives_do_not_cross_themselves() {
    for shape in [
        Shape::Box { size: Vec3::new(1.0, 2.0, 3.0) },
        Shape::Cylinder { radius: 1.0, height: 2.0 },
        Shape::Sphere { radius: 1.0 },
    ] {
        let mesh = shape.mesh(DEFAULT_TOLERANCE);
        let triangles: Vec<[u32; 3]> = mesh.triangles.iter().map(|t| t.points).collect();
        assert!(self_intersections(&mesh.points, &triangles).is_empty(), "{shape:?}");
    }
}

#[test]
fn overlapping_boxes_cross_between_them_only() {
    let box_mesh = |at: Vec3| Shape::Box { size: Vec3::ONE * 2.0 }.mesh(DEFAULT_TOLERANCE).placed(&Transform::at(at));
    let (a, b) = (box_mesh(Vec3::ZERO), box_mesh(Vec3::ONE));
    let mut points = a.points.clone();
    points.extend(&b.points);
    let mut triangles: Vec<[u32; 3]> = a.triangles.iter().map(|t| t.points).collect();
    let first = triangles.len() as u32;
    triangles.extend(b.triangles.iter().map(|t| t.points.map(|p| p + 8)));
    let pairs = self_intersections(&points, &triangles);
    assert!(!pairs.is_empty());
    assert!(pairs.iter().all(|&[s, t]| s < first && t >= first));
}

#[test]
fn neighbours_cross_only_when_folded_onto_each_other() {
    // Sharing the side 1-2, flat: no crossing.
    assert!(self_intersections(&P, &[[0, 1, 2], [1, 3, 2]]).is_empty());
    // Folded: the second lies on the first's side of 1-2.
    let folded = [P[0], P[1], P[2], Vec3::new(0.5, 0.5, 0.0)];
    assert_eq!(self_intersections(&folded, &[[0, 1, 2], [1, 3, 2]]), [[0, 1]]);
    // Bent out of the plane: they meet only along the side.
    let bent = [P[0], P[1], P[2], Vec3::new(0.5, 0.5, 1.0)];
    assert!(self_intersections(&bent, &[[0, 1, 2], [1, 3, 2]]).is_empty());
}

#[test]
fn triangles_sharing_a_point_cross_when_they_meet_elsewhere() {
    let points = [
        P[0],
        P[1],
        P[2],
        // Through the first triangle, from below to above.
        Vec3::new(0.5, 0.5, -1.0),
        Vec3::new(0.5, 0.5, 1.0),
        // Away from it.
        Vec3::new(-1.0, -1.0, 1.0),
        Vec3::new(-1.0, 0.0, 2.0),
    ];
    assert_eq!(self_intersections(&points, &[[0, 1, 2], [0, 3, 4]]), [[0, 1]]);
    assert!(self_intersections(&points, &[[0, 1, 2], [0, 5, 6]]).is_empty());
}

use super::Random;
use crate::kernel::intersect::{Contact, Feature, intersect};
use crate::math::Vec3;
use crate::math::predicates::{Point, Sign, compare_on, orient2d_points, orient3d, orient3d_points};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn features(contact: &Contact) -> Vec<Feature> {
    match contact {
        Contact::Crossing(ends) => ends.to_vec(),
        Contact::Coplanar { polygon, .. } => polygon.iter().map(|(f, _)| *f).collect(),
    }
}

fn points(contact: &Contact, a: &[Vec3; 3], b: &[Vec3; 3]) -> Vec<Point> {
    features(contact).iter().map(|f| f.point([a, b])).collect()
}

fn same(p: &Point, q: &Point) -> bool {
    (0..3).all(|k| compare_on(k, p, q).is_eq())
}

/// On the plane of `t` and inside it or on its border.
fn on_triangle(t: &[Vec3; 3], p: &Point) -> bool {
    let corners = t.map(Point::Explicit);
    if orient3d_points([&corners[0], &corners[1], &corners[2], p]) != Sign::Zero {
        return false;
    }
    let normal = (t[1] - t[0]).cross(t[2] - t[0]).to_array();
    let axis = (0..3).max_by(|&i, &j| normal[i].abs().total_cmp(&normal[j].abs())).unwrap();
    let front = orient2d_points(axis, [&corners[0], &corners[1], &corners[2]]);
    (0..3).all(|e| orient2d_points(axis, [&corners[e], &corners[(e + 1) % 3], p]) * front != Sign::Negative)
}

/// What every contact must satisfy: its points lie in both triangles, and
/// swapping the triangles finds the same points.
fn check(a: &[Vec3; 3], b: &[Vec3; 3]) -> Option<Contact> {
    let contact = intersect(a, b);
    let swapped = intersect(b, a);
    assert_eq!(contact.is_some(), swapped.is_some(), "{a:?} {b:?}");
    let (Some(contact), Some(swapped)) = (contact, swapped) else {
        return None;
    };
    let found = points(&contact, a, b);
    for p in &found {
        assert!(on_triangle(a, p) && on_triangle(b, p), "{a:?} {b:?} {contact:?}");
    }
    let other = points(&swapped, b, a);
    for p in &found {
        assert!(other.iter().any(|q| same(p, q)), "{a:?} {b:?}: {contact:?} against {swapped:?}");
    }
    Some(contact)
}

#[test]
fn apart_triangles_do_not_meet() {
    let a = [v(0.0, 0.0, 0.0), v(4.0, 0.0, 0.0), v(0.0, 4.0, 0.0)];
    let above = [v(0.0, 0.0, 1.0), v(1.0, 0.0, 2.0), v(0.0, 1.0, 3.0)];
    assert_eq!(check(&a, &above), None);
    // Crosses the plane, but beside the triangle.
    let beside = [v(5.0, 5.0, -1.0), v(6.0, 5.0, 1.0), v(5.0, 6.0, 1.0)];
    assert_eq!(check(&a, &beside), None);
}

#[test]
fn piercing_triangle_crosses_in_a_segment() {
    let a = [v(0.0, 0.0, 0.0), v(4.0, 0.0, 0.0), v(0.0, 4.0, 0.0)];
    let b = [v(1.0, 1.0, -1.0), v(2.0, 1.0, -1.0), v(1.5, 1.0, 1.0)];
    let Some(Contact::Crossing(ends)) = check(&a, &b) else {
        panic!("a crossing");
    };
    assert!(ends.iter().all(|f| matches!(f, Feature::EdgePlane { tri: 1, .. })));
    let [p, q] = ends.map(|f| f.point([&a, &b]).to_vec3());
    // Along n_a × n_b: +Z × -Y = +X.
    assert!(q.x > p.x);
    assert!((p - v(1.25, 1.0, 0.0)).length() < 1e-12 && (q - v(1.75, 1.0, 0.0)).length() < 1e-12);
}

#[test]
fn touching_contacts_are_vertices() {
    let a = [v(0.0, 0.0, 0.0), v(4.0, 0.0, 0.0), v(0.0, 4.0, 0.0)];
    // A vertex resting on the face.
    let resting = [v(1.0, 1.0, 0.0), v(2.0, 1.0, 1.0), v(1.0, 2.0, 1.0)];
    let Some(Contact::Crossing([p, q])) = check(&a, &resting) else {
        panic!("a touch");
    };
    assert_eq!((p, q), (Feature::Vertex { tri: 1, vertex: 0 }, Feature::Vertex { tri: 1, vertex: 0 }));

    // Neighbours of a mesh: a shared edge, folded.
    let folded = [v(4.0, 0.0, 0.0), v(0.0, 0.0, 0.0), v(2.0, -1.0, 1.0)];
    let Some(Contact::Crossing(ends)) = check(&a, &folded) else {
        panic!("a shared edge");
    };
    assert!(ends.iter().all(|f| matches!(f, Feature::Vertex { .. })));

    // A shared vertex only.
    let corner = [v(0.0, 0.0, 0.0), v(-1.0, 0.0, 1.0), v(0.0, -1.0, 1.0)];
    let Some(Contact::Crossing([p, q])) = check(&a, &corner) else {
        panic!("a shared vertex");
    };
    assert!(same(&p.point([&a, &corner]), &q.point([&a, &corner])));
}

/// Two edges crossing in a point, their triangles in different planes.
#[test]
fn crossing_edges_meet_in_a_point() {
    let a = [v(0.0, 0.0, 0.0), v(4.0, 0.0, 0.0), v(0.0, 4.0, 0.0)];
    let b = [v(1.0, -1.0, 0.0), v(1.0, 1.0, 0.0), v(1.0, 0.0, 2.0)];
    let contact = check(&a, &b).expect("edges that cross");
    let found = points(&contact, &a, &b);
    let target = Point::Explicit(v(1.0, 0.0, 0.0));
    assert!(found.iter().any(|p| same(p, &target)));
}

#[test]
fn coplanar_triangles_share_a_polygon() {
    let a = [v(0.0, 0.0, 0.0), v(6.0, 0.0, 0.0), v(0.0, 6.0, 0.0)];
    // Inside: the polygon is the inner triangle.
    let inner = [v(1.0, 1.0, 0.0), v(2.0, 1.0, 0.0), v(1.0, 2.0, 0.0)];
    let Some(contact @ Contact::Coplanar { .. }) = check(&a, &inner) else {
        panic!("coplanar");
    };
    let polygon = features(&contact);
    assert_eq!(polygon.len(), 3);
    // Facing the other way, the polygon still runs counter-clockwise like `a`.
    let flipped = [inner[0], inner[2], inner[1]];
    let Some(contact @ Contact::Coplanar { .. }) = check(&a, &flipped) else {
        panic!("coplanar");
    };
    let polygon = features(&contact);
    assert_convex_like(&a, &flipped, &polygon);

    // Two triangles crossing as a star: a hexagon of edge crossings.
    let up = [v(0.0, 0.0, 1.0), v(6.0, 0.0, 1.0), v(3.0, 5.0, 1.0)];
    let down = [v(0.0, 3.0, 1.0), v(3.0, -2.0, 1.0), v(6.0, 3.0, 1.0)];
    let Some(contact @ Contact::Coplanar { .. }) = check(&up, &down) else {
        panic!("coplanar");
    };
    let polygon = features(&contact);
    assert_eq!(polygon.len(), 6);
    assert!(polygon.iter().all(|f| matches!(f, Feature::EdgeEdge { .. })));
    assert_convex_like(&up, &down, &polygon);

    // Apart in the same plane.
    let apart = [v(10.0, 10.0, 0.0), v(11.0, 10.0, 0.0), v(10.0, 11.0, 0.0)];
    assert_eq!(check(&a, &apart), None);
}

/// Adjacent faces of two boxes: a shared edge, or a single shared vertex.
#[test]
fn coplanar_touching_is_a_segment_or_a_point() {
    let a = [v(0.0, 0.0, 0.0), v(2.0, 0.0, 0.0), v(0.0, 2.0, 0.0)];
    let along = [v(2.0, 0.0, 0.0), v(0.0, 2.0, 0.0), v(2.0, 2.0, 0.0)];
    let Some(contact @ Contact::Coplanar { .. }) = check(&a, &along) else {
        panic!("touching");
    };
    let polygon = features(&contact);
    assert_eq!(polygon.len(), 2);
    let corner = [v(2.0, 0.0, 0.0), v(3.0, 0.0, 0.0), v(3.0, -1.0, 0.0)];
    let Some(contact @ Contact::Coplanar { .. }) = check(&a, &corner) else {
        panic!("touching");
    };
    let polygon = features(&contact);
    assert_eq!(polygon, [Feature::Vertex { tri: 1, vertex: 0 }]);
}

/// Every turn of the polygon is counter-clockwise seen from `a`'s front.
fn assert_convex_like(a: &[Vec3; 3], b: &[Vec3; 3], polygon: &[Feature]) {
    let normal = (a[1] - a[0]).cross(a[2] - a[0]).to_array();
    let axis = (0..3).max_by(|&i, &j| normal[i].abs().total_cmp(&normal[j].abs())).unwrap();
    let front = Sign::of(normal[axis]);
    let p: Vec<Point> = polygon.iter().map(|f| f.point([a, b])).collect();
    for k in 0..p.len() {
        let [x, y, z] = [0, 1, 2].map(|d| &p[(k + d) % p.len()]);
        assert_eq!(orient2d_points(axis, [x, y, z]) * front, Sign::Positive, "{polygon:?}");
    }
}

/// Generic random pairs against a plain reference: two triangles in general
/// position meet exactly when an edge of one passes through the other.
#[test]
fn random_pairs_match_edge_tests() {
    let mut random = Random(30);
    let mut met = 0;
    for _ in 0..20000 {
        let a = [0; 3].map(|_| random.point(4.0));
        let b = [0; 3].map(|_| random.point(4.0) + Vec3::X * 2.0);
        let mut generic = true;
        let mut pierces = |t: &[Vec3; 3], u: &[Vec3; 3]| {
            (0..3).any(|e| {
                let [p, q] = [u[e], u[(e + 1) % 3]];
                let ends = [p, q].map(|x| orient3d(t[0], t[1], t[2], x));
                let around = [0, 1, 2].map(|k| orient3d(p, q, t[k], t[(k + 1) % 3]));
                generic &= !ends.contains(&Sign::Zero) && !around.contains(&Sign::Zero);
                ends[0] != ends[1] && around[1] == around[0] && around[2] == around[0]
            })
        };
        let expected = pierces(&a, &b) || pierces(&b, &a);
        if !generic {
            continue;
        }
        let contact = check(&a, &b);
        assert_eq!(contact.is_some(), expected, "{a:?} {b:?}");
        met += expected as u32;
    }
    assert!(met > 1000);
}

/// Degenerate random pairs: vertices on a coarse grid make shared planes,
/// touching vertices and coplanar overlaps common.
#[test]
fn random_grid_pairs_are_consistent() {
    let mut random = Random(31);
    let mut kinds = [0; 3];
    for _ in 0..20000 {
        let corner = |random: &mut Random| {
            let mut p = [0; 3].map(|_| random.integer(3) as f64);
            if random.next(1.0) > 0.0 {
                p[2] = 0.0;
            }
            Vec3::from(p)
        };
        let [a, b] = [0; 2].map(|_| [0; 3].map(|_| corner(&mut random)));
        let degenerate = |t: &[Vec3; 3]| (t[1] - t[0]).cross(t[2] - t[0]).length() == 0.0;
        if degenerate(&a) || degenerate(&b) {
            continue;
        }
        let kind = match check(&a, &b) {
            None => 0,
            Some(Contact::Crossing(_)) => 1,
            Some(Contact::Coplanar { .. }) => 2,
        };
        kinds[kind] += 1;
    }
    assert!(kinds.iter().all(|&n| n > 200), "{kinds:?}");
}

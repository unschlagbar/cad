use crate::kernel::cdt::Triangulation;
use crate::math::Vec3;
use crate::math::predicates::Point;

fn at(x: f64, y: f64) -> Point {
    Point::Explicit(Vec3::new(x, y, 0.0))
}

fn smallest_angle(c: [Vec3; 3]) -> f64 {
    (0..3)
        .map(|k| {
            let (u, v) = (c[(k + 1) % 3] - c[k], c[(k + 2) % 3] - c[k]);
            u.cross(v).length().atan2(u.dot(v))
        })
        .fold(f64::INFINITY, f64::min)
}

/// Points nearly in line under a segment that cuts across their
/// triangles: filling the polygon below the segment makes no triangle of
/// three of them.
#[test]
fn points_nearly_in_line_make_no_sliver() {
    for bend in [1e-12, -1e-12] {
        let corners = [(0, at(0.0, 0.0)), (1, at(10.0, 0.0)), (2, at(5.0, 10.0))];
        let mut triangulation = Triangulation::new(corners.clone());
        let mut points: Vec<Point> = corners.iter().map(|(_, p)| p.clone()).collect();
        let row = (0..7).map(|i| at(2.0 + i as f64, 1.0 + bend * (i as f64 - 3.0).abs()));
        for p in row.chain([at(1.5, 2.0), at(8.5, 2.0)]) {
            triangulation.insert_point(points.len() as u32, p.clone(), p.approx());
            points.push(p);
        }
        let (from, to) = (points.len() as u32 - 2, points.len() as u32 - 1);
        triangulation.insert_segment(from, to, |_, _| {});
        triangulation.improve();
        let triangles: Vec<[u32; 3]> = triangulation.triangles().collect();
        for t in &triangles {
            let angle = smallest_angle(t.map(|i| points[i as usize].to_vec3()));
            assert!(angle > 1e-6, "bend {bend}, triangle {t:?}: smallest angle {angle}");
        }
        let edges: Vec<[u32; 2]> = triangles.iter().flat_map(|&[a, b, c]| [[a, b], [b, c], [c, a]]).collect();
        assert!(edges.contains(&[from, to]) || edges.contains(&[to, from]), "the segment is an edge");
    }
}

//! Where triangles of one mesh cross or touch each other, decided exactly.
//! Neighbours meet where they share points, which is no crossing; anything
//! more is.

use std::cmp::Ordering;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

use super::bvh::{Aabb, Bvh};
use super::intersect::{Contact, Feature, intersect};
use crate::math::Vec3;
use crate::math::predicates::{Point, Sign, compare_on, orient2d_points, orient3d};

/// The pairs of triangles, `[lower, higher]` index, that meet anywhere but
/// at the points they share. Triangles must not be degenerate, and points
/// must be welded: two points at one place are one point.
pub fn self_intersections(points: &[Vec3], triangles: &[[u32; 3]]) -> Vec<[u32; 2]> {
    let corners = |t: usize| triangles[t].map(|p| points[p as usize]);
    let boxes: Vec<Aabb> = (0..triangles.len()).map(|t| Aabb::around(corners(t))).collect();
    let tree = Bvh::new(&boxes);
    // Threads take blocks of triangles; each pair is tested from its lower triangle.
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut found: Vec<[u32; 2]> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut found = Vec::new();
                    loop {
                        let start = next.fetch_add(BLOCK, AtomicOrdering::Relaxed);
                        if start >= triangles.len() {
                            break found;
                        }
                        for a in start..(start + BLOCK).min(triangles.len()) {
                            tree.for_overlapping(&boxes[a], |b| {
                                let b = b as usize;
                                if a < b && boxes[a].overlaps(&boxes[b]) && crosses(points, triangles[a], triangles[b]) {
                                    found.push([a as u32, b as u32]);
                                }
                            });
                        }
                    }
                })
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().unwrap()).collect()
    });
    found.sort_unstable();
    found
}

/// Triangles a thread takes at a time.
const BLOCK: usize = 4096;

/// Whether triangles `a` and `b` meet anywhere but at their shared points.
pub fn crosses(points: &[Vec3], a: [u32; 3], b: [u32; 3]) -> bool {
    let mut shared = [(0, 0); 3];
    let mut count = 0;
    for (i, p) in a.iter().enumerate() {
        if let Some(j) = b.iter().position(|q| q == p) {
            shared[count] = (i, j);
            count += 1;
        }
    }
    let tris = [a, b].map(|t| t.map(|p| points[p as usize]));
    match shared[..count] {
        [] => intersect(&tris[0], &tris[1]).is_some(),
        [(i, j)] if apart_at(tris, i, j) || apart_at([tris[1], tris[0]], j, i) => false,
        [(i, j)] => match intersect(&tris[0], &tris[1]) {
            None => false,
            Some(Contact::Crossing(ends)) => ends.iter().any(|f| !at_shared(f, (i, j), tris)),
            Some(Contact::Coplanar { polygon, .. }) => polygon.iter().any(|(f, _)| !at_shared(f, (i, j), tris)),
        },
        [(i0, _), (i1, _)] => {
            // Planes that differ meet only in the line of the shared side; in
            // one plane, the triangles overlap when folded onto one side of it.
            let r = tris[0][3 - i0 - i1];
            let s = tris[1][(0..3).find(|&k| b[k] != a[i0] && b[k] != a[i1]).unwrap()];
            let (p, q) = (tris[0][i0], tris[0][i1]);
            if orient3d(p, q, r, s) != Sign::Zero {
                return false;
            }
            let [p, q, r, s] = [p, q, r, s].map(Point::Explicit);
            let axis = (0..3).find(|&axis| orient2d_points(axis, [&p, &q, &r]) != Sign::Zero).unwrap();
            orient2d_points(axis, [&p, &q, &r]) == orient2d_points(axis, [&p, &q, &s])
        }
        _ => false,
    }
}

/// Whether triangle `tris[0]`, which shares its `i`th point with the `j`th
/// of `tris[1]`, lies on one side of the other's plane but for that point:
/// then they meet only there. Decided without the shared point, whose exact
/// zero would cost the slow path of every predicate.
fn apart_at(tris: [[Vec3; 3]; 2], i: usize, j: usize) -> bool {
    let [a, b] = tris;
    let plane = [b[j], b[(j + 1) % 3], b[(j + 2) % 3]];
    let side = |p: Vec3| orient3d(plane[0], plane[1], plane[2], p);
    let (s, t) = (side(a[(i + 1) % 3]), side(a[(i + 2) % 3]));
    s != Sign::Zero && s == t
}

/// Whether contact point `feature` is the point the triangles share, the
/// `i`th of the first and the `j`th of the second.
fn at_shared(feature: &Feature, (i, j): (usize, usize), tris: [[Vec3; 3]; 2]) -> bool {
    match *feature {
        Feature::Vertex { tri: 0, vertex } => vertex == i,
        Feature::Vertex { vertex, .. } => vertex == j,
        // Inside an edge of one triangle: never a corner of it, and the
        // shared point is a corner of both.
        Feature::EdgePlane { .. } => false,
        Feature::EdgeEdge { .. } => {
            let point = feature.point([&tris[0], &tris[1]]);
            let shared = Point::Explicit(tris[0][i]);
            (0..3).all(|axis| compare_on(axis, &point, &shared) == Ordering::Equal)
        }
    }
}

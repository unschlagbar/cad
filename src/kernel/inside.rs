//! Whether a point lies inside a closed mesh, decided exactly by casting a
//! ray along an axis and counting the triangles it passes through.

use super::Mesh;
use super::bvh::{Aabb, Bvh};
use crate::math::Vec3;
use crate::math::predicates::{Point, Sign, orient2d_points, orient3d};

/// `None` when `p` lies on the surface, or every axis ray grazes an edge
/// or a vertex. `tree` holds the mesh's triangles.
pub fn contains(mesh: &Mesh, tree: &Bvh, p: Vec3) -> Option<bool> {
    let point = Point::Explicit(p);
    'directions: for (axis, ahead) in [(0, Sign::Positive), (1, Sign::Positive), (2, Sign::Positive)]
        .into_iter()
        .chain([(0, Sign::Negative), (1, Sign::Negative), (2, Sign::Negative)])
    {
        let mut ray = Aabb::around([p]);
        if ahead == Sign::Positive {
            ray.max[axis] = f32::INFINITY;
        } else {
            ray.min[axis] = f32::NEG_INFINITY;
        }
        let mut candidates = Vec::new();
        tree.for_overlapping(&ray, |t| candidates.push(t));
        let mut crossings = 0;
        for t in candidates {
            let corners = mesh.corners(t);
            let [a, b, c] = corners.map(Point::Explicit);
            // Seen along the axis: the triangle's facing, then where `p` falls.
            let facing = orient2d_points(axis, [&a, &b, &c]);
            if facing == Sign::Zero {
                continue;
            }
            let sides = [(&a, &b), (&b, &c), (&c, &a)].map(|(x, y)| orient2d_points(axis, [x, y, &point]) * facing);
            if sides.contains(&Sign::Negative) {
                continue;
            }
            if sides.contains(&Sign::Zero) {
                continue 'directions;
            }
            match orient3d(corners[0], corners[1], corners[2], p) * facing {
                Sign::Zero => return None,
                // The plane lies ahead where `p` is behind it as seen along the ray.
                side if side == -ahead => crossings += 1,
                _ => {}
            }
        }
        return Some(crossings % 2 == 1);
    }
    None
}

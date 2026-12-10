//! What searching a mesh needs beyond the mesh itself: built once, and kept
//! for as long as the mesh does not change (an imported mesh during a drag).

use super::Mesh;
use super::bvh::{Aabb, Bvh};

pub struct MeshIndex {
    /// Over the triangles: item `i` is triangle `i`.
    pub tree: Bvh,
    /// Per triangle and edge (edge `e` runs from point `e` to `e + 1`): the
    /// triangle across it. Where more than two triangles meet at an edge,
    /// one of those running it the other way.
    pub neighbours: Vec<[u32; 3]>,
}

impl MeshIndex {
    /// The mesh must be closed.
    pub fn new(mesh: &Mesh) -> Self {
        let boxes: Vec<Aabb> = (0..mesh.triangles.len()).map(|t| Aabb::around(mesh.corners(t as u32))).collect();
        // Each edge by its points, ascending, then whether it runs backwards.
        let mut sides: Vec<([u32; 2], bool, u32, u8)> = Vec::with_capacity(mesh.triangles.len() * 3);
        for (t, triangle) in mesh.triangles.iter().enumerate() {
            let p = triangle.points;
            for e in 0..3 {
                let (a, b) = (p[e], p[(e + 1) % 3]);
                sides.push(([a.min(b), a.max(b)], a > b, t as u32, e as u8));
            }
        }
        sides.sort_unstable();
        let mut neighbours = vec![[u32::MAX; 3]; mesh.triangles.len()];
        for run in sides.chunk_by(|x, y| x.0 == y.0) {
            let split = run.partition_point(|side| !side.1);
            let (forward, backward) = run.split_at(split);
            assert!(
                forward.len() == backward.len(),
                "a mesh to index must be closed"
            );
            for (&(_, _, s, e), &(_, _, t, f)) in forward.iter().zip(backward) {
                neighbours[s as usize][e as usize] = t;
                neighbours[t as usize][f as usize] = s;
            }
        }
        Self {
            tree: Bvh::new(&boxes),
            neighbours,
        }
    }
}

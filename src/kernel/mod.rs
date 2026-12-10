//! Geometry of bodies: triangle meshes whose triangles belong to faces with a
//! surface, and the edges and vertices where faces meet. Knows nothing about
//! the GPU or the UI.

// The kernel's booleans are their first callers outside the tests and the bench.
#[cfg_attr(not(test), expect(dead_code))]
pub mod boolean;
#[cfg_attr(not(test), expect(dead_code))]
pub mod bvh;
#[cfg_attr(not(test), expect(dead_code))]
mod cdt;
#[cfg_attr(not(test), expect(dead_code))]
pub mod inside;
#[cfg_attr(not(test), expect(dead_code))]
pub mod intersect;
#[cfg_attr(not(test), expect(dead_code))]
pub mod mesh_index;
mod primitives;

pub use primitives::Shape;

use std::collections::HashMap;

use crate::math::Vec3;

/// A closed triangle mesh. Points are shared between the triangles of all
/// faces, so faces meet exactly.
#[derive(Debug)]
pub struct Mesh {
    pub points: Vec<Vec3>,
    /// Counter-clockwise seen from outside.
    pub triangles: Vec<Triangle>,
    pub faces: Vec<Face>,
    pub edges: Vec<Edge>,
    pub vertices: Vec<Vertex>,
}

#[derive(Clone, Copy, Debug)]
pub struct Triangle {
    pub points: [u32; 3],
    pub face: u32,
}

/// Its name, from where it comes, is `Shape::face_names` at its index.
#[derive(Clone, Copy, Debug)]
pub struct Face {
    pub surface: Surface,
}

#[derive(Clone, Copy, Debug)]
pub enum Surface {
    /// Through `origin`: a plane face can carry a sketch.
    Plane {
        // Sketches on faces are its first readers outside the tests.
        #[cfg_attr(not(test), expect(dead_code))]
        origin: Vec3,
        normal: Vec3,
    },
    /// Around `axis` through `origin`.
    Cylinder {
        origin: Vec3,
        axis: Vec3,
    },
    Sphere {
        center: Vec3,
    },
}

impl Surface {
    /// The outward unit normal at `p`, a point on the surface.
    pub fn normal_at(&self, p: Vec3) -> Vec3 {
        match *self {
            Surface::Plane { normal, .. } => normal,
            Surface::Cylinder { origin, axis } => {
                let d = p - origin;
                (d - axis * d.dot(axis)).normalize()
            }
            Surface::Sphere { center } => (p - center).normalize(),
        }
    }
}

/// A polyline between two faces.
#[derive(Clone, Debug)]
pub struct Edge {
    #[cfg(test)]
    pub faces: [u32; 2],
    /// In order along the edge. A closed edge does not repeat its first point.
    pub points: Vec<u32>,
    pub closed: bool,
}

/// A face, edge or vertex of a mesh, by its index there. Indices are stable
/// for a kind of shape: the same element of every box has the same index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Element {
    Face(u32),
    Edge(u32),
    Vertex(u32),
}

/// A point where edges end.
#[derive(Clone, Copy, Debug)]
pub struct Vertex {
    pub point: u32,
}

impl Mesh {
    /// Builds a mesh from its triangles and faces and derives its edges and
    /// vertices: an edge runs where triangles of two faces meet, and a vertex
    /// sits where such a line ends, branches or changes to another face pair.
    pub fn new(points: Vec<Vec3>, triangles: Vec<Triangle>, faces: Vec<Face>) -> Self {
        // Each triangle side by its points (the smaller in the high half), with its face.
        let mut sides: Vec<(u64, u32)> = Vec::with_capacity(triangles.len() * 3);
        for triangle in &triangles {
            let [a, b, c] = triangle.points;
            for (p, q) in [(a, b), (b, c), (c, a)] {
                sides.push(((u64::from(p.min(q)) << 32) | u64::from(p.max(q)), triangle.face));
            }
        }
        sides.sort_unstable();

        // Segments where two faces meet, sorted by face pair, then points.
        let mut segments: Vec<([u32; 2], u32, u32)> = sides
            .chunk_by(|x, y| x.0 == y.0)
            .filter_map(|run| match *run {
                [(key, f), (_, g)] if f != g => Some(([f.min(g), f.max(g)], (key >> 32) as u32, key as u32)),
                _ => None,
            })
            .collect();
        segments.sort_unstable();

        // Per point: how many segments touch it and whether they share one face pair.
        let mut touching: HashMap<u32, (u32, Option<[u32; 2]>, bool)> = HashMap::new();
        for &(pair, p, q) in &segments {
            for point in [p, q] {
                let entry = touching.entry(point).or_insert((0, Some(pair), false));
                entry.0 += 1;
                entry.2 |= entry.1 != Some(pair);
            }
        }
        let mut vertices: Vec<Vertex> = touching
            .iter()
            .filter(|(_, (count, _, mixed))| *count != 2 || *mixed)
            .map(|(&point, _)| Vertex { point })
            .collect();
        vertices.sort_unstable_by_key(|v| v.point);
        let is_vertex = |point: u32| vertices.binary_search_by_key(&point, |v| v.point).is_ok();

        let mut edges = Vec::new();
        for group in segments.chunk_by(|a, b| a.0 == b.0) {
            #[cfg(test)]
            let pair = group[0].0;
            let mut neighbours: HashMap<u32, Vec<u32>> = HashMap::new();
            for &(_, p, q) in group {
                neighbours.entry(p).or_default().push(q);
                neighbours.entry(q).or_default().push(p);
            }
            let mut starts: Vec<u32> = neighbours.keys().copied().collect();
            // Open edges first, from their vertex; what is left are closed loops.
            starts.sort_unstable_by_key(|&p| (!is_vertex(p), p));
            for start in starts {
                while let Some(points) = walk(&mut neighbours, start, &is_vertex) {
                    let closed = points.len() > 2 && points.first() == points.last();
                    let mut points = points;
                    if closed {
                        points.pop();
                    }
                    edges.push(Edge {
                        #[cfg(test)]
                        faces: pair,
                        points,
                        closed,
                    });
                }
            }
        }

        Self {
            points,
            triangles,
            faces,
            edges,
            vertices,
        }
    }
}

impl Mesh {
    /// The points of triangle `t`.
    pub fn corners(&self, t: u32) -> [Vec3; 3] {
        self.triangles[t as usize].points.map(|p| self.points[p as usize])
    }

    /// The points an element covers: a face's triangles' points, an edge's
    /// points, a vertex's point. Points shared by triangles come once per use.
    pub fn element_points(&self, element: Element) -> Vec<Vec3> {
        let point = |&p: &u32| self.points[p as usize];
        match element {
            Element::Face(face) => self
                .triangles
                .iter()
                .filter(|t| t.face == face)
                .flat_map(|t| t.points.iter().map(point))
                .collect(),
            Element::Edge(edge) => self.edges[edge as usize].points.iter().map(point).collect(),
            Element::Vertex(vertex) => vec![point(&self.vertices[vertex as usize].point)],
        }
    }

    /// The edges connected to `edge` through vertices where exactly two
    /// edges end, `edge` first, then in the order they are reached.
    pub fn edge_chain(&self, edge: u32) -> Vec<u32> {
        let mut ending: HashMap<u32, Vec<u32>> = HashMap::new();
        for (i, e) in self.edges.iter().enumerate().filter(|(_, e)| !e.closed) {
            for end in [e.points[0], *e.points.last().unwrap()] {
                ending.entry(end).or_default().push(i as u32);
            }
        }
        let mut chain = vec![edge];
        let mut next = 0;
        while let Some(&at) = chain.get(next) {
            next += 1;
            let e = &self.edges[at as usize];
            if e.closed {
                continue;
            }
            for end in [e.points[0], *e.points.last().unwrap()] {
                if let [a, b] = ending[&end][..] {
                    let other = if a == at { b } else { a };
                    if !chain.contains(&other) {
                        chain.push(other);
                    }
                }
            }
        }
        chain
    }
}

/// Follows unused segments from `start` until a vertex or back to `start`,
/// using them up. `None` when no segment leaves `start`.
fn walk(
    neighbours: &mut HashMap<u32, Vec<u32>>,
    start: u32,
    is_vertex: &impl Fn(u32) -> bool,
) -> Option<Vec<u32>> {
    let mut points = vec![start];
    let mut at = start;
    loop {
        let Some(next) = neighbours.get_mut(&at).and_then(|n| n.pop()) else {
            break;
        };
        let back = neighbours.get_mut(&next).unwrap();
        let i = back.iter().position(|&p| p == at).unwrap();
        back.swap_remove(i);
        points.push(next);
        at = next;
        if at == start || is_vertex(at) {
            break;
        }
    }
    (points.len() > 1).then_some(points)
}

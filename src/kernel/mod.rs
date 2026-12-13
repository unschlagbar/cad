//! Geometry of bodies: triangle meshes whose triangles belong to faces with a
//! surface, and the edges and vertices where faces meet. Knows nothing about
//! the GPU or the UI.

// The kernel's booleans are their first callers outside the tests and the bench.
#[cfg_attr(not(test), expect(dead_code))]
pub mod boolean;
pub mod bvh;
pub mod cdt;
#[cfg_attr(not(test), expect(dead_code))]
pub mod sweep;
pub mod import;
pub mod inside;
pub mod intersect;
pub mod mesh_index;
mod primitives;
#[cfg_attr(not(test), expect(dead_code))]
pub mod region;
pub mod self_intersect;
pub mod soup;

pub use primitives::{DEFAULT_TOLERANCE, Shape};

use std::collections::HashMap;

use crate::math::{Transform, Vec3, closest_on_triangle};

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
    /// Whether its outside is the surface's inside, as for a face of a
    /// subtracted solid.
    pub reversed: bool,
}

impl Face {
    /// A face whose outside is its surface's.
    pub const fn new(surface: Surface) -> Self {
        Self { surface, reversed: false }
    }

    /// The outward unit normal at `p`, a point on the face; `None` for a
    /// freeform surface.
    pub fn normal_at(&self, p: Vec3) -> Option<Vec3> {
        let normal = self.surface.normal_at(p)?;
        Some(if self.reversed { -normal } else { normal })
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Surface {
    /// Through `origin`: a plane face can carry a sketch.
    Plane {
        origin: Vec3,
        normal: Vec3,
    },
    /// A round cylinder around the local Z axis, placed by a transform
    /// with `origin` its translation and `normals` the inverse transpose of
    /// the rest (`Transform::normal_axes`): a scaled cylinder is elliptic.
    Cylinder {
        origin: Vec3,
        normals: [Vec3; 3],
    },
    /// A sphere around the local origin, placed like a cylinder: a scaled
    /// sphere is an ellipsoid.
    Sphere {
        center: Vec3,
        normals: [Vec3; 3],
    },
    /// A round cone around the local Z axis with its apex at the local
    /// origin, `slope` its radius per unit of height, both halves; placed
    /// like a cylinder.
    Cone {
        apex: Vec3,
        normals: [Vec3; 3],
        slope: f64,
    },
    /// A torus around the local Z axis, its tube's centre `major` from it
    /// (negative: on the far side of the axis from the points); placed like
    /// a cylinder. The tube's radius follows from the points.
    Torus {
        center: Vec3,
        normals: [Vec3; 3],
        major: f64,
    },
    /// Known only by its triangles (an import's curved faces): its normals
    /// come from them.
    Freeform,
}

impl Surface {
    /// A curved surface in its own frame.
    pub const UNPLACED: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];

    /// The outward unit normal at `p`, a point on the surface; `None` for a
    /// freeform surface.
    pub fn normal_at(&self, p: Vec3) -> Option<Vec3> {
        // A point's local coordinates are its offsets along `normals`, and a
        // local normal (the gradient there) maps to the world through them.
        let normal = |origin: Vec3, normals: [Vec3; 3], gradient: &dyn Fn([f64; 3]) -> [f64; 3]| {
            let g = gradient(normals.map(|axis| axis.dot(p - origin)));
            (normals[0] * g[0] + normals[1] * g[1] + normals[2] * g[2]).normalize()
        };
        Some(match *self {
            Surface::Plane { normal, .. } => normal,
            Surface::Cylinder { origin, normals } => normal(origin, normals, &|[x, y, _]| [x, y, 0.0]),
            Surface::Sphere { center, normals } => normal(center, normals, &|local| local),
            Surface::Cone { apex, normals, slope } => normal(apex, normals, &|[x, y, z]| {
                let r = x.hypot(y);
                [x / r, y / r, -z.signum() * slope]
            }),
            Surface::Torus { center, normals, major } => normal(center, normals, &|[x, y, z]| {
                let r = x.hypot(y);
                [x - major * x / r, y - major * y / r, z]
            }),
            Surface::Freeform => return None,
        })
    }

    /// The surface moved by `transform`.
    pub fn placed(&self, transform: &Transform) -> Surface {
        let matrix = transform.matrix();
        let n = transform.normal_axes();
        let normal = |v: Vec3| n[0] * v.x + n[1] * v.y + n[2] * v.z;
        match *self {
            Surface::Plane { origin, normal: v } => Surface::Plane {
                origin: matrix.transform_point(origin),
                normal: normal(v).normalize(),
            },
            Surface::Cylinder { origin, normals } => Surface::Cylinder {
                origin: matrix.transform_point(origin),
                normals: normals.map(normal),
            },
            Surface::Sphere { center, normals } => Surface::Sphere {
                center: matrix.transform_point(center),
                normals: normals.map(normal),
            },
            Surface::Cone { apex, normals, slope } => Surface::Cone {
                apex: matrix.transform_point(apex),
                normals: normals.map(normal),
                slope,
            },
            Surface::Torus { center, normals, major } => Surface::Torus {
                center: matrix.transform_point(center),
                normals: normals.map(normal),
                major,
            },
            Surface::Freeform => Surface::Freeform,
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
    /// The mesh moved by `transform`, its surfaces with it.
    pub fn placed(&self, transform: &Transform) -> Mesh {
        let matrix = transform.matrix();
        Mesh {
            points: self.points.iter().map(|&p| matrix.transform_point(p)).collect(),
            triangles: self.triangles.clone(),
            faces: (self.faces.iter())
                .map(|f| Face {
                    surface: f.surface.placed(transform),
                    reversed: f.reversed,
                })
                .collect(),
            edges: self.edges.clone(),
            vertices: self.vertices.clone(),
        }
    }

    /// The points of triangle `t`.
    pub fn corners(&self, t: u32) -> [Vec3; 3] {
        self.triangles[t as usize].points.map(|p| self.points[p as usize])
    }

    /// The outward unit normal of `face` at `p`, a point on it or near it:
    /// its surface's, or on a freeform face the nearest triangle's.
    pub fn face_normal(&self, face: u32, p: Vec3) -> Option<Vec3> {
        if let Some(normal) = self.faces.get(face as usize)?.normal_at(p) {
            return Some(normal);
        }
        let distance = |t: u32| (closest_on_triangle(p, self.corners(t)) - p).length();
        let nearest = (0..self.triangles.len() as u32)
            .filter(|&t| self.triangles[t as usize].face == face)
            .min_by(|&s, &t| distance(s).total_cmp(&distance(t)))?;
        let [a, b, c] = self.corners(nearest);
        Some((b - a).cross(c - a).normalize())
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

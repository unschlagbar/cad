use std::{f64::consts::TAU, sync::OnceLock};

use super::{Face, Mesh, Surface, Triangle};
use crate::math::Vec3;

/// The chord tolerance a document starts with, in model units (mm).
pub const DEFAULT_TOLERANCE: f64 = 0.01;
/// Most segments around a curved surface, whatever the tolerance.
const MAX_SEGMENTS: u32 = 1024;
/// The largest turn of one segment, in radians (5°), so a small circle
/// still looks round: at least 72 segments around.
const MAX_STEP: f64 = TAU / 72.0;

/// Face names, in face order: where each face comes from, the same for any
/// parameters.
const BOX_FACES: [&str; 6] = ["box +X", "box -X", "box +Y", "box -Y", "box +Z", "box -Z"];
const CYLINDER_FACES: [&str; 3] = ["cylinder side", "cylinder bottom", "cylinder top"];
const SPHERE_FACES: [&str; 1] = ["sphere"];

/// A parametric primitive, centred on the origin. Lengths in model units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Box {
        size: Vec3,
    },
    /// Its axis is Z.
    Cylinder {
        radius: f64,
        height: f64,
    },
    Sphere {
        radius: f64,
    },
}

impl Shape {
    pub fn name(&self) -> &'static str {
        match self {
            Shape::Box { .. } => "Box",
            Shape::Cylinder { .. } => "Cylinder",
            Shape::Sphere { .. } => "Sphere",
        }
    }

    /// The names of its mesh's faces, in face order.
    pub fn face_names(&self) -> &'static [&'static str] {
        match self {
            Shape::Box { .. } => &BOX_FACES,
            Shape::Cylinder { .. } => &CYLINDER_FACES,
            Shape::Sphere { .. } => &SPHERE_FACES,
        }
    }

    /// The radius of a sphere around the origin that holds the shape.
    pub fn bounding_radius(&self) -> f64 {
        match *self {
            Shape::Box { size } => size.length() / 2.0,
            Shape::Cylinder { radius, height } => radius.hypot(height / 2.0),
            Shape::Sphere { radius } => radius,
        }
    }

    /// Equal for equal parameters: two shapes with the same key have the same mesh.
    pub fn key(&self) -> (u8, [u64; 3]) {
        let kind = match self {
            Shape::Box { .. } => 0,
            Shape::Cylinder { .. } => 1,
            Shape::Sphere { .. } => 2,
        };
        (kind, self.dimensions().map(f64::to_bits))
    }

    /// The names of its dimensions, in the order of [`Shape::dimensions`].
    pub fn dimension_names(&self) -> &'static [&'static str] {
        match self {
            Shape::Box { .. } => &["Width", "Depth", "Height"],
            Shape::Cylinder { .. } => &["Radius", "Height"],
            Shape::Sphere { .. } => &["Radius"],
        }
    }

    /// Its dimensions, lengths along X, Y and Z for a box; past the named
    /// ones, zero.
    pub fn dimensions(&self) -> [f64; 3] {
        match *self {
            Shape::Box { size } => size.to_array(),
            Shape::Cylinder { radius, height } => [radius, height, 0.0],
            Shape::Sphere { radius } => [radius, 0.0, 0.0],
        }
    }

    /// The same kind of shape with dimension `i` set to `value`.
    pub fn with_dimension(&self, i: usize, value: f64) -> Shape {
        let mut d = self.dimensions();
        d[i] = value;
        match self {
            Shape::Box { .. } => Shape::Box { size: d.into() },
            Shape::Cylinder { .. } => Shape::Cylinder {
                radius: d[0],
                height: d[1],
            },
            Shape::Sphere { .. } => Shape::Sphere { radius: d[0] },
        }
    }

    /// How many faces, edges and vertices its mesh has: the same for every
    /// shape of a kind at any tolerance, so each kind's are counted once.
    pub fn element_counts(&self) -> [u32; 3] {
        static COUNTS: [OnceLock<[u32; 3]>; 3] = [const { OnceLock::new() }; 3];
        *COUNTS[self.key().0 as usize].get_or_init(|| {
            let mesh = self.mesh(DEFAULT_TOLERANCE);
            [mesh.faces.len(), mesh.edges.len(), mesh.vertices.len()].map(|n| n as u32)
        })
    }

    /// Its mesh, curved surfaces subdivided so that no point of the mesh
    /// lies farther than `tolerance` from the surface and no segment turns
    /// more than `MAX_STEP`, up to `MAX_SEGMENTS` around, which wins over
    /// the tolerance (a sphere of radius 100 at 0.001 still meets it). The
    /// points depend
    /// only on the parameters and the tolerance, so equal surfaces of two
    /// bodies in the same place get the same points.
    pub fn mesh(&self, tolerance: f64) -> Mesh {
        match *self {
            Shape::Box { size } => cuboid(size * 0.5),
            Shape::Cylinder { radius, height } => cylinder(radius, height / 2.0, tolerance),
            Shape::Sphere { radius } => sphere(radius, tolerance),
        }
    }
}

/// Segments around a full turn in steps of at most `step` radians and
/// `MAX_STEP`.
fn turn_segments(step: f64) -> u32 {
    ((TAU / step.min(MAX_STEP)).ceil() as u32).min(MAX_SEGMENTS)
}

/// A circle's segments: a chord's middle lies `radius (1 - cos(step / 2))`
/// inside it.
fn circle_segments(radius: f64, tolerance: f64) -> u32 {
    let t = (tolerance / radius).min(1.0);
    turn_segments(2.0 * (1.0 - t).acos())
}

/// A sphere's segments around, and its rings, in steps of at most the
/// same angle. A triangle of a step's square is at most `radius * step /
/// sqrt(2)` around its circumcentre, which lies `radius - sqrt(radius² -
/// that²)` inside the sphere.
fn sphere_segments(radius: f64, tolerance: f64) -> (u32, u32) {
    let t = (tolerance / radius).min(1.0);
    let around = turn_segments((2.0 * t * (2.0 - t)).sqrt());
    (around, around.div_ceil(2).max(2))
}

fn cuboid(half: Vec3) -> Mesh {
    let points = (0..8)
        .map(|i| {
            let sign = |bit: u32| if i >> bit & 1 == 1 { 1.0 } else { -1.0 };
            Vec3::new(sign(0) * half.x, sign(1) * half.y, sign(2) * half.z)
        })
        .collect();
    // Corners counter-clockwise seen from outside; point index bits are x, y, z.
    let sides: [(Vec3, [u32; 4]); 6] = [
        (Vec3::X, [1, 3, 7, 5]),
        (-Vec3::X, [0, 4, 6, 2]),
        (Vec3::Y, [2, 6, 7, 3]),
        (-Vec3::Y, [0, 1, 5, 4]),
        (Vec3::Z, [4, 5, 7, 6]),
        (-Vec3::Z, [0, 2, 3, 1]),
    ];
    let mut triangles = Vec::new();
    let mut faces = Vec::new();
    for (face, (normal, [a, b, c, d])) in sides.into_iter().enumerate() {
        let face = face as u32;
        triangles.push(Triangle {
            points: [a, b, c],
            face,
        });
        triangles.push(Triangle {
            points: [a, c, d],
            face,
        });
        faces.push(Face {
            surface: Surface::Plane {
                origin: normal.scale_by(half),
                normal,
            },
        });
    }
    Mesh::new(points, triangles, faces)
}

fn cylinder(radius: f64, half_height: f64, tolerance: f64) -> Mesh {
    const SIDE: u32 = 0;
    const BOTTOM: u32 = 1;
    const TOP: u32 = 2;
    let segments = circle_segments(radius, tolerance);
    let ring = |z: f64| {
        (0..segments).map(move |i| {
            let (sin, cos) = (TAU * i as f64 / segments as f64).sin_cos();
            Vec3::new(radius * cos, radius * sin, z)
        })
    };
    let mut points: Vec<Vec3> = ring(-half_height).chain(ring(half_height)).collect();
    let bottom_center = points.len() as u32;
    points.push(Vec3::new(0.0, 0.0, -half_height));
    points.push(Vec3::new(0.0, 0.0, half_height));
    let top_center = bottom_center + 1;

    let mut triangles = Vec::new();
    for i in 0..segments {
        let j = (i + 1) % segments;
        let (b0, b1, t0, t1) = (i, j, segments + i, segments + j);
        triangles.push(Triangle {
            points: [b0, b1, t1],
            face: SIDE,
        });
        triangles.push(Triangle {
            points: [b0, t1, t0],
            face: SIDE,
        });
        triangles.push(Triangle {
            points: [bottom_center, b1, b0],
            face: BOTTOM,
        });
        triangles.push(Triangle {
            points: [top_center, t0, t1],
            face: TOP,
        });
    }
    let faces = vec![
        Face {
            surface: Surface::Cylinder {
                origin: Vec3::ZERO,
                normals: Surface::UNPLACED,
            },
        },
        Face {
            surface: Surface::Plane {
                origin: Vec3::new(0.0, 0.0, -half_height),
                normal: -Vec3::Z,
            },
        },
        Face {
            surface: Surface::Plane {
                origin: Vec3::new(0.0, 0.0, half_height),
                normal: Vec3::Z,
            },
        },
    ];
    Mesh::new(points, triangles, faces)
}

/// A UV sphere with a single point at each pole.
fn sphere(radius: f64, tolerance: f64) -> Mesh {
    let (segments, rings) = sphere_segments(radius, tolerance);
    let mut points = vec![Vec3::new(0.0, 0.0, -radius), Vec3::new(0.0, 0.0, radius)];
    for ring in 1..rings {
        let (sin_polar, cos_polar) = (TAU / 2.0 * ring as f64 / rings as f64).sin_cos();
        for i in 0..segments {
            let (sin, cos) = (TAU * i as f64 / segments as f64).sin_cos();
            points.push(Vec3::new(sin_polar * cos, sin_polar * sin, -cos_polar) * radius);
        }
    }
    let at = |ring: u32, i: u32| 2 + (ring - 1) * segments + i % segments;

    let mut triangles = Vec::new();
    let mut push = |points| triangles.push(Triangle { points, face: 0 });
    for i in 0..segments {
        push([0, at(1, i + 1), at(1, i)]);
        for ring in 1..rings - 1 {
            let (a, b) = (at(ring, i), at(ring, i + 1));
            let (c, d) = (at(ring + 1, i), at(ring + 1, i + 1));
            push([a, b, d]);
            push([a, d, c]);
        }
        push([1, at(rings - 1, i), at(rings - 1, i + 1)]);
    }
    let faces = vec![Face {
        surface: Surface::Sphere {
            center: Vec3::ZERO,
            normals: Surface::UNPLACED,
        },
    }];
    Mesh::new(points, triangles, faces)
}

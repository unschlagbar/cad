//! A sketch's references to the model. A reference names faces, not edges:
//! an edge on the sketch's plane is where another face's surface crosses
//! the plane (a line or circle), and a corner is where two such crossings
//! meet. Each evaluation places every reference there, nearest where it
//! was, and the sketch is solved again, so what is constrained to the
//! model follows it.

use super::{
    Solid,
    feature::{FaceKey, FaceRef},
};
use crate::{
    kernel::{
        Surface,
        section::{Section, plane_section},
    },
    math::{Transform, Vec3},
    sketch::Reference,
};

/// What of the model a reference is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModelRef {
    /// Where a face's surface crosses the sketch's plane: a line or circle.
    Section(FaceRef),
    /// Where two faces' sections meet: a point.
    Corner(FaceRef, FaceRef),
}

impl ModelRef {
    pub fn faces(&self) -> Vec<FaceRef> {
        match *self {
            Self::Section(face) => vec![face],
            Self::Corner(a, b) => vec![a, b],
        }
    }

    pub fn faces_mut(&mut self) -> Vec<&mut FaceRef> {
        match self {
            Self::Section(face) => vec![face],
            Self::Corner(a, b) => vec![a, b],
        }
    }
}

/// A face's surface in the world, and a point of it.
pub(super) fn face_surface(solid: &Solid, key: FaceKey, tolerance: f64) -> Option<(Surface, Vec3)> {
    let index = match key {
        FaceKey::Index(i) => i as usize,
        FaceKey::Swept(origin) => solid.source.swept_face(origin)?,
    };
    let mesh = solid.source.mesh(tolerance);
    let face = mesh.faces.get(index)?;
    let triangle = mesh.triangles.iter().find(|t| t.face as usize == index)?;
    let point = solid.transform.matrix().transform_point(mesh.points[triangle.points[0] as usize]);
    Some((face.surface.placed(&solid.transform), point))
}

/// `model` placed in the sketch on `frame`, nearest `now`, of its kind;
/// `surface` gives each face's surface and a point of it.
pub(super) fn place(
    model: &ModelRef,
    frame: Transform,
    now: Reference,
    surface: impl Fn(&FaceRef) -> Option<(Surface, Vec3)>,
) -> Option<Reference> {
    let sections = |face: &FaceRef| surface(face).map(|(surface, point)| sections(&surface, point, frame));
    match (*model, now) {
        (ModelRef::Section(face), Reference::Line(a, b)) => {
            let probe = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
            let line = (sections(&face)?.into_iter())
                .filter_map(|s| match s {
                    Curve::Line(p, d) => Some((p, d)),
                    Curve::Circle(..) => None,
                })
                .min_by(|x, y| line_distance(*x, probe).total_cmp(&line_distance(*y, probe)))?;
            Some(Reference::Line(onto(line, a), onto(line, b)))
        }
        (ModelRef::Section(face), Reference::Circle { center, radius }) => {
            let probe = [center[0] + radius, center[1]];
            let circle = (sections(&face)?.into_iter())
                .filter_map(|s| match s {
                    Curve::Circle(c, r) => Some((c, r)),
                    Curve::Line(..) => None,
                })
                .min_by(|x, y| circle_distance(*x, probe).total_cmp(&circle_distance(*y, probe)))?;
            Some(Reference::Circle { center: circle.0, radius: circle.1 })
        }
        (ModelRef::Corner(f, g), Reference::Point(at)) => {
            let (a, b) = (sections(&f)?, sections(&g)?);
            let points = a.iter().flat_map(|x| b.iter().flat_map(move |y| meet(*x, *y)));
            let nearest = points.min_by(|p, q| distance(*p, at).total_cmp(&distance(*q, at)))?;
            Some(Reference::Point(nearest))
        }
        _ => None,
    }
}

/// A section in the sketch's coordinates: a line through a point along a
/// unit direction, or a circle.
#[derive(Clone, Copy, Debug)]
enum Curve {
    Line([f64; 2], [f64; 2]),
    Circle([f64; 2], f64),
}

fn sections(surface: &Surface, point: Vec3, frame: Transform) -> Vec<Curve> {
    let normal = frame.rotation.rotate(Vec3::Z);
    let Some(local) = frame.matrix().inverse() else { return Vec::new() };
    let flat = |p: Vec3| {
        let p = local.transform_point(p);
        [p.x, p.y]
    };
    (plane_section(surface, point, frame.translation, normal).into_iter())
        .map(|section| match section {
            Section::Line { point, direction } => {
                let (p, q) = (flat(point), flat(point + direction));
                let d = [q[0] - p[0], q[1] - p[1]];
                let length = d[0].hypot(d[1]);
                Curve::Line(p, [d[0] / length, d[1] / length])
            }
            Section::Circle { center, radius } => Curve::Circle(flat(center), radius),
        })
        .collect()
}

fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn onto((p, d): ([f64; 2], [f64; 2]), at: [f64; 2]) -> [f64; 2] {
    let t = (at[0] - p[0]) * d[0] + (at[1] - p[1]) * d[1];
    [p[0] + d[0] * t, p[1] + d[1] * t]
}

fn line_distance(line: ([f64; 2], [f64; 2]), at: [f64; 2]) -> f64 {
    distance(onto(line, at), at)
}

fn circle_distance((c, r): ([f64; 2], f64), at: [f64; 2]) -> f64 {
    (distance(c, at) - r).abs()
}

/// Where two sections meet.
fn meet(a: Curve, b: Curve) -> Vec<[f64; 2]> {
    match (a, b) {
        (Curve::Line(p, d), Curve::Line(q, e)) => {
            let cross = d[0] * e[1] - d[1] * e[0];
            if cross.abs() < 1e-12 {
                return Vec::new();
            }
            let t = ((q[0] - p[0]) * e[1] - (q[1] - p[1]) * e[0]) / cross;
            vec![[p[0] + d[0] * t, p[1] + d[1] * t]]
        }
        (Curve::Line(p, d), Curve::Circle(c, r)) | (Curve::Circle(c, r), Curve::Line(p, d)) => {
            let foot = onto((p, d), c);
            let off = distance(foot, c);
            if off > r {
                return Vec::new();
            }
            let half = (r * r - off * off).sqrt();
            vec![[foot[0] + d[0] * half, foot[1] + d[1] * half], [foot[0] - d[0] * half, foot[1] - d[1] * half]]
        }
        (Curve::Circle(c, r), Curve::Circle(k, s)) => {
            let between = distance(c, k);
            if between == 0.0 || between > r + s || between < (r - s).abs() {
                return Vec::new();
            }
            let along = (between * between + r * r - s * s) / (2.0 * between);
            let half = (r * r - along * along).max(0.0).sqrt();
            let u = [(k[0] - c[0]) / between, (k[1] - c[1]) / between];
            let foot = [c[0] + u[0] * along, c[1] + u[1] * along];
            vec![[foot[0] - u[1] * half, foot[1] + u[0] * half], [foot[0] + u[1] * half, foot[1] - u[0] * half]]
        }
    }
}

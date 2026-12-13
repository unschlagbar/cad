//! Where a surface crosses a plane, for the crossings that are lines and
//! circles: a plane across the plane, a round cylinder upright on it or
//! lying along it, a round sphere, and a round cone or torus upright on it.
//! Other crossings (ellipses, a freeform face) give nothing.

use super::Surface;
use crate::math::Vec3;

/// Relative tolerance for upright, lying and round.
const SQUARE: f64 = 1e-9;

/// A line or circle in the world, the circle in the plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Section {
    Line { point: Vec3, direction: Vec3 },
    Circle { center: Vec3, radius: f64 },
}

/// Where `surface` crosses the plane through `origin` with unit `normal`;
/// `on` is a point of the surface, which a curved surface takes its radius
/// from.
pub fn plane_section(surface: &Surface, on: Vec3, origin: Vec3, normal: Vec3) -> Vec<Section> {
    // How far along the axis through `at` the plane lies, for an upright axis.
    let upright = |at: Vec3, axis: Vec3| (axis.cross(normal).length() < SQUARE).then(|| (origin - at).dot(normal) / axis.dot(normal));
    match *surface {
        Surface::Plane { origin: o, normal: n } => {
            let direction = n.cross(normal);
            let length = direction.length();
            if length < SQUARE {
                return Vec::new();
            }
            // On both planes: n·x = n·o and normal·x = normal·origin.
            let point = (normal.cross(direction) * n.dot(o) + direction.cross(n) * normal.dot(origin)) * (1.0 / (length * length));
            vec![Section::Line { point, direction: direction * (1.0 / length) }]
        }
        Surface::Cylinder { origin: o, normals } => {
            let Some((axis, _)) = round(normals, false) else { return Vec::new() };
            let off = on - o;
            let radius = (off - axis * off.dot(axis)).length();
            if let Some(t) = upright(o, axis) {
                return vec![Section::Circle { center: o + axis * t, radius }];
            }
            if axis.dot(normal).abs() > SQUARE {
                return Vec::new();
            }
            // Lying along the plane: the lines where the plane cuts it.
            let height = (o - origin).dot(normal);
            if height.abs() > radius {
                return Vec::new();
            }
            let base = o - normal * height;
            let across = normal.cross(axis).normalize();
            let half = (radius * radius - height * height).sqrt();
            let mut lines = vec![Section::Line { point: base + across * half, direction: axis }];
            if half > 0.0 {
                lines.push(Section::Line { point: base - across * half, direction: axis });
            }
            lines
        }
        Surface::Sphere { center, normals } => {
            if round(normals, true).is_none() {
                return Vec::new();
            }
            let (radius, height) = ((on - center).length(), (center - origin).dot(normal));
            match height.abs() < radius {
                true => vec![Section::Circle { center: center - normal * height, radius: (radius * radius - height * height).sqrt() }],
                false => Vec::new(),
            }
        }
        Surface::Cone { apex, normals, slope } => {
            let Some((axis, _)) = round(normals, true) else { return Vec::new() };
            match upright(apex, axis) {
                Some(t) if t != 0.0 => vec![Section::Circle { center: apex + axis * t, radius: t.abs() * slope }],
                _ => Vec::new(),
            }
        }
        Surface::Torus { center, normals, major } => {
            let Some((axis, scale)) = round(normals, true) else { return Vec::new() };
            let Some(t) = upright(center, axis) else { return Vec::new() };
            let major = major * scale;
            let off = on - center;
            let along = off.dot(axis);
            let tube = ((off - axis * along).length() - major).hypot(along);
            if t.abs() >= tube {
                return Vec::new();
            }
            let half = (tube * tube - t * t).sqrt();
            let mut radii = vec![(major + half).abs(), (major - half).abs()];
            radii.dedup_by(|a, b| (*a - *b).abs() <= SQUARE * major.abs().max(half));
            (radii.into_iter().filter(|&r| r > 0.0)).map(|radius| Section::Circle { center: center + axis * t, radius }).collect()
        }
        Surface::Freeform => Vec::new(),
    }
}

/// The axis of a placement and its scale (a local length times it is a
/// world length), when the placement keeps the surface round: its
/// `normals` square to each other, the first two of one length, and with
/// `uniform` the third too.
fn round(normals: [Vec3; 3], uniform: bool) -> Option<(Vec3, f64)> {
    let [x, y, z] = normals;
    let length = x.length();
    let square = |a: Vec3, b: Vec3| a.dot(b).abs() <= SQUARE * length * length;
    let same = |a: Vec3| (a.length() - length).abs() <= SQUARE * length;
    (square(x, y) && square(y, z) && square(x, z) && same(y) && (!uniform || same(z))).then(|| (z.normalize(), 1.0 / length))
}

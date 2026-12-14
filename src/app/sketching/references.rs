//! The model in the sketch: each edge of the model on the sketch's plane
//! and each corner of two such edges' faces becomes a reference the sketch
//! can snap to and be constrained to.

use super::super::App;
use crate::{
    doc::{FaceRef, ModelRef, Recipe},
    kernel::Surface,
    math::{Transform, Vec3},
    sketch::Reference,
};

impl App {
    /// Gives the sketch being edited what of the model lies on its plane,
    /// as references: each edge on it as the section of the face beside it
    /// that is not the plane, each corner where two such faces meet. Faces
    /// of features after the sketch are left out, since it cannot refer to them.
    pub(in crate::app) fn refresh_sketch_snaps(&mut self) {
        let Some(mode) = &self.sketching else { return };
        let frame = mode.frame;
        let Some(to_plane) = frame.matrix().inverse() else { return };
        let normal = frame.rotation.rotate(Vec3::Z);
        let features = self.doc.features();
        let end = mode.feature.and_then(|id| features.iter().position(|f| f.id == id)).unwrap_or(self.doc.rollback());
        let before = |face: &FaceRef| features[..end].iter().any(|f| f.id == face.feature);
        // On the plane within a hundredth of the meshing tolerance.
        let near = self.doc.tolerance() * 0.01;
        let mut model: Vec<(ModelRef, Reference)> = Vec::new();
        for body in self.doc.tops() {
            let (mesh, placement) = match &body.recipe {
                Recipe::Solid(solid) => (solid.source.mesh(self.doc.tolerance()), solid.transform),
                Recipe::Boolean { .. } => match self.derived.shown(body.id) {
                    Some(shown) => (shown.mesh.clone(), Transform::IDENTITY),
                    None => continue,
                },
            };
            let matrix = placement.matrix();
            let on_plane = |point: u32| {
                let local = to_plane.transform_point(matrix.transform_point(mesh.points[point as usize]));
                (local.z.abs() <= near).then_some([local.x, local.y])
            };
            let flat = |face: u32| match mesh.faces[face as usize].surface.placed(&placement) {
                Surface::Plane { origin, normal: n } => n.cross(normal).length() < 1e-9 && (origin - frame.translation).dot(normal).abs() <= near,
                _ => false,
            };
            // The faces of the edges on the plane at each of their ends.
            let mut ends: Vec<(u32, [f64; 2], FaceRef)> = Vec::new();
            for edge in &mesh.edges {
                let Some(line) = edge.points.iter().map(|&p| on_plane(p)).collect::<Option<Vec<_>>>() else { continue };
                let Some(&face) = edge.faces.iter().find(|&&f| !flat(f)) else { continue };
                let Some(face) = self.doc.face_ref(body.id, face).filter(before) else { continue };
                if !edge.closed {
                    ends.extend([(edge.points[0], line[0], face), (*edge.points.last().unwrap(), line[line.len() - 1], face)]);
                }
                let Some(along) = edge_shape(&line, near) else { continue };
                let section = ModelRef::Section(face);
                if let Some(placed) = self.doc.place_reference(&section, frame, along) {
                    model.push((section, placed));
                }
            }
            ends.sort_by_key(|&(point, ..)| point);
            for run in ends.chunk_by(|a, b| a.0 == b.0) {
                let (_, at, a) = run[0];
                let Some(&(.., b)) = run.iter().find(|(.., f)| *f != a) else { continue };
                let corner = ModelRef::Corner(a, b);
                if let Some(placed) = self.doc.place_reference(&corner, frame, Reference::Point(at)) {
                    model.push((corner, placed));
                }
            }
        }
        if let Some(mode) = &mut self.sketching {
            mode.set_model(model);
        }
    }
}

/// What an edge's polyline is, roughly: a line where its points lie in
/// one within `near`, else the circle through its first, middle and last
/// points (a third of the way round for a closed one).
fn edge_shape(points: &[[f64; 2]], near: f64) -> Option<Reference> {
    let (a, b) = (points[0], points[points.len() - 1]);
    let chord = (b[0] - a[0]).hypot(b[1] - a[1]);
    let off_chord = |p: &[f64; 2]| ((p[0] - a[0]) * (b[1] - a[1]) - (p[1] - a[1]) * (b[0] - a[0])).abs() / chord;
    if chord > 0.0 && points.iter().all(|p| off_chord(p) <= near) {
        return Some(Reference::Line(a, b));
    }
    let n = points.len();
    let [p, q, r] = match chord > 0.0 {
        true => [a, points[n / 2], b],
        false => [points[0], points[n / 3], points[2 * n / 3]],
    };
    // The circle through three points.
    let d = 2.0 * (p[0] * (q[1] - r[1]) + q[0] * (r[1] - p[1]) + r[0] * (p[1] - q[1]));
    if d == 0.0 {
        return None;
    }
    let s = |v: [f64; 2]| v[0] * v[0] + v[1] * v[1];
    let center = [
        (s(p) * (q[1] - r[1]) + s(q) * (r[1] - p[1]) + s(r) * (p[1] - q[1])) / d,
        (s(p) * (r[0] - q[0]) + s(q) * (p[0] - r[0]) + s(r) * (q[0] - p[0])) / d,
    ];
    Some(Reference::Circle { center, radius: (p[0] - center[0]).hypot(p[1] - center[1]) })
}

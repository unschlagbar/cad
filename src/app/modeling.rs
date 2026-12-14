//! The modelling commands on bodies: adding a shape, deleting, duplicating,
//! booleans of two bodies, and the Hole tool.

use winit::event_loop::ActiveEventLoop;

use super::{App, properties::LastOp, redraw::RedrawFlags, transform::Tool};
use crate::{
    doc::{Body, BodyId, FeatureKind, Hole, Op, Selected},
    kernel::{Element, Shape},
    math::{Transform, Vec3},
    ui,
};

impl App {
    /// Adds a body of `shape` at the origin as one step, which the adjust
    /// panel can change.
    pub(super) fn add_shape(&mut self, shape: Shape) {
        let feature = self.doc.new_solid(shape, Transform::IDENTITY);
        let (at, id) = (self.doc.rollback(), feature.id);
        let FeatureKind::Solid(solid) = feature.kind.clone() else {
            unreachable!("a new solid");
        };
        if self.commit(self.doc.adding(vec![feature])) {
            self.set_last_op(Some(LastOp::Add { at, id, solid }));
        }
    }

    /// Removes the selected bodies as one step.
    pub(super) fn delete_selected(&mut self) {
        let bodies = self.selection.bodies();
        if !bodies.is_empty() {
            self.commit(self.doc.removal(&bodies));
        }
    }

    /// Copies the selected bodies as one undo step, selects the copies, with
    /// the same elements, and starts moving them.
    pub(super) fn duplicate(&mut self, event_loop: &ActiveEventLoop) {
        let (copies, of) = self.doc.copies(&self.selection.bodies());
        if copies.is_empty() {
            return;
        }
        let copy_of = |id: BodyId| of.get(&id).copied();
        let items: Vec<Selected> = (self.selection.items().iter())
            .filter_map(|item| match *item {
                Selected::Body(id) => Some(Selected::Body(copy_of(id)?)),
                Selected::Element(id, element) => Some(Selected::Element(copy_of(id)?, element)),
                Selected::Region(..) | Selected::Plane(_) => None,
            })
            .collect();
        self.commit(self.doc.adding(copies));
        self.selection.replace(items);
        self.redraw.mark(RedrawFlags::SELECTION);
        self.start_transform(event_loop, Tool::Move, None);
    }

    /// A boolean of the two selected bodies, the active one first: what
    /// the other adds to it, takes from it, or shares with it. The result
    /// becomes the selection.
    pub(super) fn combine(&mut self, op: Op) {
        let bodies = self.selection.bodies();
        let (Some(target), &[a, b]) = (self.active_body(), &bodies[..]) else {
            return;
        };
        let tool = if a == target { b } else { a };
        let Some(feature) = self.doc.combine(op, [target, tool]) else {
            return;
        };
        if self.commit(self.doc.adding(vec![feature])) {
            self.selection.replace([Selected::Body(target)]);
            self.redraw.mark(RedrawFlags::SELECTION);
        }
    }

    /// Starts the Hole tool, or stops it when it waits.
    pub(super) fn toggle_hole(&mut self) {
        match self.placing_hole {
            true => self.stop_hole(),
            false => self.start_hole(),
        }
    }

    /// Starts the Hole tool, which waits for a click on a face.
    pub(super) fn start_hole(&mut self) {
        self.placing_hole = true;
        self.refresh_hover();
        self.redraw.mark(RedrawFlags::SELECTION);
    }

    pub(super) fn stop_hole(&mut self) {
        if std::mem::take(&mut self.placing_hole) {
            self.refresh_hover();
            self.redraw.mark(RedrawFlags::SELECTION);
        }
    }

    /// Places a hole through the hovered face's body at the hovered point,
    /// as one step, and starts typing its diameter.
    pub(super) fn place_hole(&mut self) {
        let Some(hit) = self.hover.hit else {
            return;
        };
        let Element::Face(face) = hit.element else {
            return;
        };
        let (Some(normal), Some(bounds)) = (self.face_normal(hit.body, face, hit.point), self.doc.bounding_sphere(hit.body)) else {
            return;
        };
        let hole = Hole::through(hit.point, normal, bounds);
        let Some(feature) = self.doc.new_hole(hit.body, hole) else {
            let name = self.doc.body(hit.body).map_or("", Body::name);
            self.notice = Some(format!("No hole: {name} is not a solid"));
            return;
        };
        self.stop_hole();
        let (at, id) = (self.doc.rollback(), feature.id);
        if self.commit(self.doc.adding(vec![feature])) {
            self.set_last_op(Some(LastOp::Hole { at, id, target: hit.body, hole }));
            self.panels.adjust.type_into(&mut self.ui, ui::Field::Diameter);
        }
    }

    /// The outward unit normal of face `face` of top body `body` at `point`,
    /// from the solid the face comes from.
    fn face_normal(&self, body: BodyId, face: u32, point: Vec3) -> Option<Vec3> {
        let (solid_id, face) = self.doc.face_source(body, face)?;
        let solid = self.doc.solid(solid_id)?;
        let local = solid.transform.matrix().inverse()?.transform_point(point);
        let n = solid.source.mesh(self.doc.tolerance()).face_normal(face, local)?;
        let [x, y, z] = solid.transform.normal_axes();
        let normal = (x * n.x + y * n.y + z * n.z).normalize();
        Some(if self.doc.subtracted(body, solid_id) { -normal } else { normal })
    }
}

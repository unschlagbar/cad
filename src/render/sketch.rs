//! Sketches over the model: every sketch of the document in a dim colour,
//! and the one being edited with what can still move, what is hovered and
//! selected, and where the cursor snaps. Drawn through the UI's overlay,
//! projected from each sketch's plane.

use std::{collections::BTreeSet, f64::consts::TAU};

use iron_oxide::{
    graphics::formats::RGBA,
    primitives::Vec2,
    ui::{Overlay, Stroke},
};
use pyronyx::vk::Rect2D;

use super::OrbitCamera;
use crate::{
    doc::{Document, FeatureId, FeatureKind},
    math::{Mat4, Transform, Vec3},
    sketch::{Entity, EntityId, Sketch},
};

/// Sketches not being edited.
const IDLE: RGBA = RGBA::rgb(0x8a, 0x86, 0x80);
/// Fully defined.
const DEFINED: RGBA = RGBA::grey(0xe8);
/// Still free to move.
const FREE: RGBA = RGBA::rgb(0x5c, 0xa8, 0xff);
const HOVERED: RGBA = RGBA::rgb(0xff, 0xd0, 0x80);
const SELECTED: RGBA = RGBA::rgb(0xff, 0x9a, 0x3c);
/// A point's radius, in logical pixels.
const POINT: f32 = 2.5;
/// The snap marker's radius, in logical pixels.
const SNAP: f32 = 6.0;
/// Segments of a full circle.
const CIRCLE_SEGMENTS: usize = 96;

/// The sketch being edited, as it is to be shown.
pub struct EditedSketch<'a> {
    pub sketch: &'a Sketch,
    /// From the sketch's plane to the world.
    pub frame: Transform,
    /// Its feature, not drawn again among the document's; `None` before its
    /// first curve.
    pub feature: Option<FeatureId>,
    /// The entities that can still move.
    pub moving: &'a BTreeSet<EntityId>,
    pub hovered: Option<EntityId>,
    pub selected: &'a [EntityId],
    /// Where a click would put a point, and whether it snapped there.
    pub cursor: Option<([f64; 2], bool)>,
}

#[derive(Default)]
pub struct SketchOverlay {
    /// Reused for each curve's projected points.
    points: Vec<Vec2<f32>>,
}

impl SketchOverlay {
    pub fn draw(
        &mut self,
        overlay: &mut Overlay,
        camera: &OrbitCamera,
        viewport: Rect2D,
        doc: &Document,
        edited: Option<&EditedSketch>,
        scale_factor: f32,
    ) {
        let skip = edited.and_then(|e| e.feature);
        for feature in doc.features().iter().take(doc.rollback()) {
            let FeatureKind::Sketch(sketch) = &feature.kind else { continue };
            if Some(feature.id) == skip {
                continue;
            }
            let Some(frame) = doc.frame(feature.id) else { continue };
            let projection = Projection::new(camera, viewport, frame);
            for (id, entity) in sketch.sketch.entities() {
                if !matches!(entity, Entity::Point { .. }) {
                    self.curve(overlay, &projection, &sketch.sketch, id, Stroke::solid(IDLE, 1.0));
                }
            }
        }
        let Some(edited) = edited else { return };
        let projection = Projection::new(camera, viewport, edited.frame);
        let color = |id: EntityId| {
            if edited.hovered == Some(id) {
                HOVERED
            } else if edited.selected.contains(&id) {
                SELECTED
            } else if edited.moving.contains(&id) {
                FREE
            } else {
                DEFINED
            }
        };
        let sketch = edited.sketch;
        for (id, entity) in sketch.entities() {
            if !matches!(entity, Entity::Point { .. }) {
                self.curve(overlay, &projection, sketch, id, Stroke::solid(color(id), 1.5));
            }
        }
        for (id, entity) in sketch.entities() {
            if let Entity::Point { at } = entity
                && let Some(p) = projection.point(*at)
            {
                let stroke = Stroke::solid(color(id), POINT * 2.0);
                overlay.arc(p, POINT * 0.5 * scale_factor, 0.0, TAU as f32, stroke);
            }
        }
        if let Some((at, snapped)) = edited.cursor
            && let Some(p) = projection.point(at)
        {
            let color = if snapped { HOVERED } else { FREE };
            overlay.arc(p, SNAP * scale_factor, 0.0, TAU as f32, Stroke::solid(color, 1.0));
        }
    }

    /// A line, circle or arc as a polyline on screen.
    fn curve(&mut self, overlay: &mut Overlay, projection: &Projection, sketch: &Sketch, id: EntityId, stroke: Stroke) {
        self.points.clear();
        let (center, radius, start, sweep) = match *sketch.entity(id).expect("an entity of the sketch") {
            Entity::Point { .. } => return,
            Entity::Line { start, end } => {
                let ends = [start, end].map(|p| sketch.point(p).and_then(|at| projection.point(at)));
                if let [Some(a), Some(b)] = ends {
                    overlay.line(a, b, stroke);
                }
                return;
            }
            Entity::Circle { center, radius } => (center, radius, 0.0, TAU),
            Entity::Arc { center, start, end } => {
                let [c, s, e] = [center, start, end].map(|p| sketch.point(p));
                let (Some(c), Some(s), Some(e)) = (c, s, e) else { return };
                let angle = |p: [f64; 2]| (p[1] - c[1]).atan2(p[0] - c[0]);
                let sweep = (angle(e) - angle(s)).rem_euclid(TAU);
                (center, sketch.radius(id).unwrap_or(0.0), angle(s), sweep)
            }
        };
        let Some(c) = sketch.point(center) else { return };
        let count = ((CIRCLE_SEGMENTS as f64 * sweep / TAU).ceil() as usize).max(1);
        for i in 0..=count {
            let angle = start + sweep * i as f64 / count as f64;
            match projection.point([c[0] + radius * angle.cos(), c[1] + radius * angle.sin()]) {
                Some(p) => self.points.push(p),
                None => return,
            }
        }
        overlay.polyline(&self.points, stroke);
    }
}

/// From a sketch's plane to the screen.
struct Projection<'a> {
    camera: &'a OrbitCamera,
    viewport: Rect2D,
    frame: Mat4,
}

impl<'a> Projection<'a> {
    fn new(camera: &'a OrbitCamera, viewport: Rect2D, frame: Transform) -> Self {
        Self { camera, viewport, frame: frame.matrix() }
    }

    fn point(&self, [x, y]: [f64; 2]) -> Option<Vec2<f32>> {
        self.camera.project(self.viewport, self.frame.transform_point(Vec3::new(x, y, 0.0)))
    }
}

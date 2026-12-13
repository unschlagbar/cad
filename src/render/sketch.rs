//! Sketches over the model: every sketch of the document in a dim colour,
//! and the one being edited with what can still move, what is hovered and
//! selected, where the cursor snaps, and a mark per constraint: an icon for
//! a geometric one, a label with its value for a dimension. Drawn through
//! the UI's overlay, projected from each sketch's plane.

use std::{collections::BTreeSet, f64::consts::TAU, fmt::Write};

use iron_oxide::{
    graphics::formats::RGBA,
    primitives::Vec2,
    ui::{FontSize, Overlay, OverlayText, Stroke},
};
use pyronyx::vk::Rect2D;

use super::{Display, OrbitCamera};
use crate::{
    doc::{Document, FeatureId, FeatureKind},
    math::{Mat4, Transform, Vec3},
    sketch::{Constraint, ConstraintId, Entity, EntityId, Item, Sketch},
};

/// Sketches not being edited.
const IDLE: RGBA = RGBA::rgb(0x8a, 0x86, 0x80);
/// Fully defined.
const DEFINED: RGBA = RGBA::grey(0xe8);
/// Still free to move.
const FREE: RGBA = RGBA::rgb(0x5c, 0xa8, 0xff);
const HOVERED: RGBA = RGBA::rgb(0xff, 0xd0, 0x80);
const SELECTED: RGBA = RGBA::rgb(0xff, 0x9a, 0x3c);
/// Constraint icons and dimension lines.
const MARK: RGBA = RGBA::grey(0xb8);
/// A point's radius, in logical pixels.
const POINT: f32 = 2.5;
/// The snap marker's radius, in logical pixels.
const SNAP: f32 = 6.0;
/// Segments of a full circle.
const CIRCLE_SEGMENTS: usize = 96;
/// An icon's half size, and the step between icons on one entity, in logical pixels.
const ICON: f32 = 5.0;
const ICON_STEP: f32 = 15.0;
/// How far an icon sits from its entity, in logical pixels.
const ICON_OFFSET: f32 = 12.0;
/// How far a dimension stands off what it measures, in logical pixels.
const DIMENSION_OFFSET: f32 = 22.0;
/// Arrow head length, in logical pixels.
const ARROW: f32 = 7.0;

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
    pub hovered: Option<Item>,
    pub selected: &'a [Item],
    /// Where a click would put a point, and whether it snapped there.
    pub cursor: Option<([f64; 2], bool)>,
    /// A dimension whose value is being typed, and the text so far.
    pub editing: Option<(ConstraintId, &'a str)>,
}

/// Where a constraint's mark is drawn, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub constraint: ConstraintId,
    pub at: Vec2<f32>,
    pub shape: MarkShape,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarkShape {
    /// A geometric constraint's icon.
    Icon,
    /// A dimension's label, with its dimension line between two points
    /// (a length or distance) or its leader from a point (a radius).
    Label { line: Option<[Vec2<f32>; 2]>, leader: Option<Vec2<f32>> },
}

impl Mark {
    /// Whether `pixel` falls on the mark.
    pub fn contains(&self, pixel: Vec2<f32>, scale_factor: f32) -> bool {
        let d = pixel - self.at;
        let (half_width, half_height) = match self.shape {
            MarkShape::Icon => (ICON + 2.0, ICON + 2.0),
            MarkShape::Label { .. } => (26.0, 9.0),
        };
        d.x.abs() <= half_width * scale_factor && d.y.abs() <= half_height * scale_factor
    }
}

/// The marks of `sketch`'s constraints on screen. Icons on one entity stand
/// in a row beside it, so they never cover each other.
pub fn marks(sketch: &Sketch, frame: Transform, camera: &OrbitCamera, viewport: Rect2D, scale_factor: f32) -> Vec<Mark> {
    let projection = Projection::new(camera, viewport, frame);
    let mut rows: Vec<(EntityId, usize)> = Vec::new();
    let mut marks = Vec::new();
    for (id, constraint) in sketch.constraints() {
        let mark = match constraint.value() {
            None => icon_at(sketch, &projection, constraint, &mut rows, scale_factor),
            Some(_) => label_at(sketch, &projection, constraint, scale_factor),
        };
        if let Some((at, shape)) = mark {
            marks.push(Mark { constraint: id, at, shape });
        }
    }
    marks
}

/// Where an entity shows on screen: a point itself, a line's middle, the
/// top right of a circle.
fn anchor(sketch: &Sketch, projection: &Projection, id: EntityId) -> Option<Vec2<f32>> {
    match *sketch.entity(id)? {
        Entity::Point { at } => projection.point(at),
        Entity::Line { start, end } => Some((projection.point(sketch.point(start)?)? + projection.point(sketch.point(end)?)?) * 0.5),
        Entity::Circle { center, radius } => projection.point(on_circle(sketch.point(center)?, radius, TAU / 8.0)),
        Entity::Arc { center, start, end } => {
            let (c, s, e) = (sketch.point(center)?, sketch.point(start)?, sketch.point(end)?);
            let angle = |p: [f64; 2]| (p[1] - c[1]).atan2(p[0] - c[0]);
            let middle = angle(s) + (angle(e) - angle(s)).rem_euclid(TAU) / 2.0;
            projection.point(on_circle(c, sketch.radius(id)?, middle))
        }
    }
}

fn on_circle(center: [f64; 2], radius: f64, angle: f64) -> [f64; 2] {
    [center[0] + radius * angle.cos(), center[1] + radius * angle.sin()]
}

fn icon_at(
    sketch: &Sketch,
    projection: &Projection,
    constraint: &Constraint,
    rows: &mut Vec<(EntityId, usize)>,
    scale_factor: f32,
) -> Option<(Vec2<f32>, MarkShape)> {
    let entities = constraint.entities();
    // On the first curve or line, else on the point.
    let host = (entities.iter().copied())
        .find(|&e| !matches!(sketch.entity(e), Some(Entity::Point { .. })))
        .unwrap_or(entities[0]);
    let at = anchor(sketch, projection, host)?;
    let slot = match rows.iter_mut().find(|(e, _)| *e == host) {
        Some((_, count)) => {
            *count += 1;
            *count - 1
        }
        None => {
            rows.push((host, 1));
            0
        }
    };
    let offset = Vec2::new(ICON_OFFSET + slot as f32 * ICON_STEP, -ICON_OFFSET) * scale_factor;
    Some((at + offset, MarkShape::Icon))
}

fn label_at(sketch: &Sketch, projection: &Projection, constraint: &Constraint, scale_factor: f32) -> Option<(Vec2<f32>, MarkShape)> {
    let point = |id| projection.point(sketch.point(id)?);
    let ends = |line| match *sketch.entity(line)? {
        Entity::Line { start, end } => Some((point(start)?, point(end)?)),
        _ => None,
    };
    // A dimension line beside `a` to `b`, standing off to its left on screen.
    let beside = |a: Vec2<f32>, b: Vec2<f32>| {
        let along = b - a;
        let length = (along.x * along.x + along.y * along.y).sqrt().max(1e-3);
        let off = Vec2::new(along.y, -along.x) * (DIMENSION_OFFSET * scale_factor / length);
        let line = [a + off, b + off];
        ((line[0] + line[1]) * 0.5, MarkShape::Label { line: Some(line), leader: None })
    };
    Some(match *constraint {
        Constraint::Length { line, .. } => {
            let (a, b) = ends(line)?;
            beside(a, b)
        }
        Constraint::Distance { a, b, .. } => beside(point(a)?, point(b)?),
        Constraint::LineDistance { point: p, line, .. } => {
            let (Some(Entity::Line { start, end }), Some(q)) = (sketch.entity(line), sketch.point(p)) else { return None };
            let (a, b) = (sketch.point(*start)?, sketch.point(*end)?);
            let d = [b[0] - a[0], b[1] - a[1]];
            let t = ((q[0] - a[0]) * d[0] + (q[1] - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]);
            let foot = projection.point([a[0] + d[0] * t, a[1] + d[1] * t])?;
            beside(foot, projection.point(q)?)
        }
        Constraint::Radius { curve, .. } | Constraint::Diameter { curve, .. } => {
            let on = anchor(sketch, projection, curve)?;
            let at = on + Vec2::new(1.0, -1.0) * (DIMENSION_OFFSET * scale_factor);
            (at, MarkShape::Label { line: None, leader: Some(on) })
        }
        Constraint::Angle { a, b, .. } => {
            let (p, q) = (anchor(sketch, projection, a)?, anchor(sketch, projection, b)?);
            ((p + q) * 0.5, MarkShape::Label { line: None, leader: None })
        }
        _ => return None,
    })
}

#[derive(Default)]
pub struct SketchOverlay {
    /// Reused for each curve's projected points.
    points: Vec<Vec2<f32>>,
    /// One per dimension label, reused from frame to frame.
    labels: Vec<OverlayText>,
    text: String,
}

impl SketchOverlay {
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        overlay: &mut Overlay,
        camera: &OrbitCamera,
        viewport: Rect2D,
        doc: &Document,
        display: &Display,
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
        let highlight = |item: Item| {
            if edited.hovered == Some(item) {
                Some(HOVERED)
            } else if edited.selected.contains(&item) {
                Some(SELECTED)
            } else {
                None
            }
        };
        let color = |id: EntityId| {
            highlight(Item::Entity(id)).unwrap_or(match edited.moving.contains(&id) {
                true => FREE,
                false => DEFINED,
            })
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
        let mut label = 0;
        for mark in marks(sketch, edited.frame, camera, viewport, scale_factor) {
            let color = highlight(Item::Constraint(mark.constraint)).unwrap_or(MARK);
            let Some(constraint) = sketch.constraint(mark.constraint) else { continue };
            match mark.shape {
                MarkShape::Icon => icon(overlay, constraint, mark.at, color, scale_factor),
                MarkShape::Label { line, leader } => {
                    let thin = Stroke::solid(color, 1.0);
                    if let Some([a, b]) = line {
                        let middle = (a + b) * 0.5;
                        overlay.arrow(middle, a, ARROW, thin);
                        overlay.arrow(middle, b, ARROW, thin);
                    }
                    if let Some(from) = leader {
                        overlay.line(from, mark.at, Stroke::dashed(color, 1.0, 3.0, 2.0));
                    }
                    self.text.clear();
                    match edited.editing {
                        Some((id, typed)) if id == mark.constraint => {
                            let _ = write!(self.text, "{typed}|");
                        }
                        _ => value_text(&mut self.text, constraint, display),
                    }
                    if self.labels.len() == label {
                        let mut text = OverlayText::new(FontSize::Small, color);
                        text.layout.tabular_digits = true;
                        self.labels.push(text);
                    }
                    let text = &mut self.labels[label];
                    text.color = match edited.editing {
                        Some((id, _)) if id == mark.constraint => HOVERED,
                        _ => color,
                    };
                    overlay.text(text, &self.text, mark.at);
                    label += 1;
                }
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
            match projection.point(on_circle(c, radius, angle)) {
                Some(p) => self.points.push(p),
                None => return,
            }
        }
        overlay.polyline(&self.points, stroke);
    }
}

/// A dimension's value as its label shows it: a length in the display
/// unit, an angle in degrees.
fn value_text(text: &mut String, constraint: &Constraint, display: &Display) {
    let decimals = display.decimals;
    let _ = match *constraint {
        Constraint::Angle { value, .. } => write!(text, "{:.decimals$}°", value.to_degrees()),
        Constraint::Diameter { value, .. } => write!(text, "Ø{:.decimals$}", display.unit.length(value)),
        Constraint::Radius { value, .. } => write!(text, "R{:.decimals$}", display.unit.length(value)),
        ref c => write!(text, "{:.decimals$}", display.unit.length(c.value().unwrap_or(0.0))),
    };
}

/// A geometric constraint's icon around `at`, drawn in strokes.
fn icon(overlay: &mut Overlay, constraint: &Constraint, at: Vec2<f32>, color: RGBA, scale_factor: f32) {
    let s = ICON * scale_factor;
    let p = |x: f32, y: f32| at + Vec2::new(x * s, y * s);
    let stroke = Stroke::solid(color, 1.5);
    let line = |overlay: &mut Overlay, a: Vec2<f32>, b: Vec2<f32>| overlay.line(a, b, stroke);
    match constraint {
        Constraint::Horizontal(_) => line(overlay, p(-1.0, 0.0), p(1.0, 0.0)),
        Constraint::Vertical(_) => line(overlay, p(0.0, -1.0), p(0.0, 1.0)),
        Constraint::Coincident(..) => overlay.arc(at, s * 0.5, 0.0, TAU as f32, Stroke::solid(color, s)),
        Constraint::PointOnLine(..) => {
            line(overlay, p(-1.0, 0.6), p(1.0, 0.6));
            overlay.arc(p(0.0, -0.1), s * 0.35, 0.0, TAU as f32, Stroke::solid(color, s * 0.7));
        }
        Constraint::PointOnCurve(..) => {
            overlay.arc(p(0.0, 1.6), s * 1.4, -2.3, 1.6, stroke);
            overlay.arc(p(0.0, 0.0), s * 0.35, 0.0, TAU as f32, Stroke::solid(color, s * 0.7));
        }
        Constraint::Parallel(..) => {
            line(overlay, p(-0.9, 1.0), p(-0.1, -1.0));
            line(overlay, p(0.1, 1.0), p(0.9, -1.0));
        }
        Constraint::Perpendicular(..) => {
            line(overlay, p(-1.0, 1.0), p(1.0, 1.0));
            line(overlay, p(0.0, 1.0), p(0.0, -1.0));
        }
        Constraint::Tangent { .. } => {
            overlay.arc(p(0.0, -0.2), s * 0.8, 0.0, TAU as f32, stroke);
            line(overlay, p(-1.0, 0.6), p(1.0, 0.6));
        }
        Constraint::Concentric(..) => {
            overlay.arc(at, s, 0.0, TAU as f32, stroke);
            overlay.arc(at, s * 0.4, 0.0, TAU as f32, stroke);
        }
        Constraint::Equal(..) => {
            line(overlay, p(-1.0, -0.4), p(1.0, -0.4));
            line(overlay, p(-1.0, 0.4), p(1.0, 0.4));
        }
        Constraint::Symmetric { .. } => {
            line(overlay, p(-0.3, -1.0), p(-1.0, 0.0));
            line(overlay, p(-1.0, 0.0), p(-0.3, 1.0));
            line(overlay, p(0.3, -1.0), p(1.0, 0.0));
            line(overlay, p(1.0, 0.0), p(0.3, 1.0));
        }
        Constraint::Midpoint(..) => {
            line(overlay, p(-1.0, 0.0), p(1.0, 0.0));
            line(overlay, p(-1.0, -0.6), p(-1.0, 0.6));
            line(overlay, p(1.0, -0.6), p(1.0, 0.6));
            overlay.arc(at, s * 0.3, 0.0, TAU as f32, Stroke::solid(color, s * 0.6));
        }
        _ => {}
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

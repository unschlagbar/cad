//! Sketches over the model: every sketch of the document in a dim colour,
//! and the one being edited with what can still move, what is hovered and
//! selected, where the cursor snaps, and a mark per constraint: an icon for
//! a geometric one, a label with its value for a dimension. Drawn through
//! the UI's overlay, projected from each sketch's plane.

use std::{collections::BTreeSet, f64::consts::TAU, fmt::Write};

use iron_oxide::{
    graphics::formats::RGBA,
    primitives::Vec2,
    ui::{FontSize, IconStroke, Overlay, OverlayText, Stroke},
};
use pyronyx::vk::Rect2D;

use super::{Display, Highlights, OrbitCamera};
use crate::{
    doc::{Document, FeatureId, FeatureKind, Selected, SketchRegion},
    math::{Mat4, Transform, Vec3},
    sketch::{Constraint, ConstraintId, ConstraintKind, Entity, EntityId, Item, Measured, Sketch},
};

/// Sketches not being edited.
const IDLE: RGBA = RGBA::rgb(0x8a, 0x86, 0x80);
/// Fully defined.
const DEFINED: RGBA = RGBA::grey(0xe8);
/// Still free to move.
const FREE: RGBA = RGBA::rgb(0x5c, 0xa8, 0xff);
/// The model where it meets the sketch's plane.
const REFERENCE: RGBA = RGBA::rgb(0xc4, 0x8c, 0xff);
/// What does not hold.
const CONFLICT: RGBA = RGBA::rgb(0xff, 0x4d, 0x4d);
const HOVERED: RGBA = RGBA::rgb(0xff, 0xd0, 0x80);
const SELECTED: RGBA = RGBA::rgb(0xff, 0x9a, 0x3c);
/// Regions, under their curves.
const HOVERED_REGION: RGBA = RGBA::rgba(0xff, 0xd0, 0x80, 0x38);
const SELECTED_REGION: RGBA = RGBA::rgba(0xff, 0x9a, 0x3c, 0x50);
/// Constraint icons and dimension lines: an accent of their own, of a
/// lightness that reads over light faces and the dark background alike.
const MARK: RGBA = RGBA::rgb(0x2e, 0xc4, 0xa6);
/// Dimension values, on their panels.
const VALUE: RGBA = RGBA::grey(0xf0);
/// Under labels and icons.
const PANEL: RGBA = RGBA::rgba(0x1c, 0x1f, 0x24, 0xc0);
const PANEL_BORDER: RGBA = RGBA::grey(0x48);
/// Behind a dimension's value that the first key typed replaces.
const SELECTED_TEXT: RGBA = RGBA::rgb(0x2a, 0x5a, 0x9a);
/// Space around a label's text inside its panel, in logical pixels.
const PANEL_PADDING: f32 = 8.0;
/// A point's radius, in logical pixels.
const POINT: f32 = 2.5;
/// The snap marker's radius, in logical pixels.
const SNAP: f32 = 6.0;
/// Segments of a full circle.
const CIRCLE_SEGMENTS: usize = 96;
/// A construction curve's dash and gap, logical px: longer than a guide's.
const CONSTRUCTION_DASH: [f32; 2] = [8.0, 4.0];
/// An icon's half size, and the step between icons on one entity, in logical pixels.
const ICON: f32 = 5.0;
const ICON_STEP: f32 = 18.0;
/// How far an icon sits from its entity, in logical pixels.
const ICON_OFFSET: f32 = 12.0;
/// How far a dimension stands off what it measures, in logical pixels.
const DIMENSION_OFFSET: f32 = 22.0;
/// Arrow head length, in logical pixels.
const ARROW: f32 = 7.0;
/// Space kept free around a label's text, in logical pixels.
const GAP: f32 = 3.0;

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
    pub hovered: Option<&'a Item>,
    pub selected: &'a [Item],
    /// Its closed regions, tinted where hovered or selected.
    pub regions: &'a [SketchRegion],
    /// Where a click would put a point, and whether it snapped there.
    pub cursor: Option<([f64; 2], bool)>,
    /// A dimension whose value is being typed, and the text so far; none
    /// before the first key, while its value shows selected.
    pub editing: Option<(ConstraintId, Option<&'a str>)>,
    /// The constraints that do not hold, drawn with their entities in red.
    pub conflicts: &'a [ConstraintId],
    /// Points the cursor lines up with, each with a guide line to it.
    pub guides: &'a [[f64; 2]],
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
    /// A dimension's label at `place` in the sketch, where it was placed or
    /// where it stands until it is.
    Label { measured: Measured, place: [f64; 2] },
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

    /// Where a dimension's label stands in the sketch.
    pub fn place(&self) -> Option<[f64; 2]> {
        match self.shape {
            MarkShape::Icon => None,
            MarkShape::Label { place, .. } => Some(place),
        }
    }
}

/// The marks of `sketch`'s constraints on screen: a dimension's label, or a
/// geometric constraint's icon beside each line or curve it names (else
/// beside its first point), so a constraint between two curves shows at
/// both. Icons on one entity stand in a row beside it, so they never cover
/// each other.
pub fn marks(sketch: &Sketch, frame: Transform, camera: &OrbitCamera, viewport: Rect2D, scale_factor: f32) -> Vec<Mark> {
    let projection = Projection::new(camera, viewport, frame);
    let mut rows: Vec<(EntityId, usize)> = Vec::new();
    let mut marks = Vec::new();
    for (id, constraint) in sketch.constraints() {
        match sketch.measured(constraint) {
            None => {
                let entities = constraint.entities();
                let curves: Vec<EntityId> =
                    entities.iter().copied().filter(|&e| !matches!(sketch.entity(e), Some(Entity::Point { .. }))).collect();
                let hosts = if curves.is_empty() { &entities[..1] } else { &curves[..] };
                for &host in hosts {
                    if let Some(at) = icon_at(sketch, &projection, host, &mut rows, scale_factor) {
                        marks.push(Mark { constraint: id, at, shape: MarkShape::Icon });
                    }
                }
            }
            Some(measured) => {
                let place = sketch.label(id).unwrap_or_else(|| default_place(&projection, measured, scale_factor));
                if let Some(at) = projection.point(place) {
                    marks.push(Mark { constraint: id, at, shape: MarkShape::Label { measured, place } });
                }
            }
        }
    }
    marks
}

/// Where a label stands until it is placed: beside a span on its left, off
/// a curve, or inside an angle.
fn default_place(projection: &Projection, measured: Measured, scale_factor: f32) -> [f64; 2] {
    let pixel = |at: [f64; 2]| projection.millimetres_per_pixel(at) * scale_factor as f64;
    let toward = |from: [f64; 2], angle: f64, distance: f64| [from[0] + angle.cos() * distance, from[1] + angle.sin() * distance];
    match measured {
        Measured::Span { from, to, along } => {
            let middle = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
            // Past the end that stands out farther to the left of `along`.
            let left = [-along[1], along[0]];
            let out = |p: [f64; 2]| (p[0] - middle[0]) * left[0] + (p[1] - middle[1]) * left[1];
            let distance = out(from).max(out(to)) + DIMENSION_OFFSET as f64 * pixel(middle);
            [middle[0] + left[0] * distance, middle[1] + left[1] * distance]
        }
        Measured::Curve { center, radius } => toward(center, TAU / 8.0, radius + 30.0 * pixel(center)),
        Measured::Angle { at, from, sweep, reach } => toward(at, from + sweep / 2.0, reach.max(40.0 * pixel(at))),
    }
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

/// Where the next icon beside entity `host` stands.
fn icon_at(
    sketch: &Sketch,
    projection: &Projection,
    host: EntityId,
    rows: &mut Vec<(EntityId, usize)>,
    scale_factor: f32,
) -> Option<Vec2<f32>> {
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
    // Beside a line on its right, across from where its length's label stands.
    if let Some(&Entity::Line { start, end }) = sketch.entity(host) {
        let (a, b) = (sketch.point(start)?, sketch.point(end)?);
        let length = (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-12);
        let middle = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
        let off = ICON_OFFSET as f64 * scale_factor as f64 * projection.millimetres_per_pixel(middle) / length;
        let at = projection.point([middle[0] + (b[1] - a[1]) * off, middle[1] - (b[0] - a[0]) * off])?;
        let along = projection.point(b)? - projection.point(a)?;
        let along = along * (1.0 / along.len().max(1e-3));
        return Some(at + along * (slot as f32 * ICON_STEP * scale_factor));
    }
    let at = anchor(sketch, projection, host)?;
    let offset = Vec2::new(ICON_OFFSET + slot as f32 * ICON_STEP, -ICON_OFFSET) * scale_factor;
    Some(at + offset)
}

#[derive(Default)]
pub struct SketchOverlay {
    /// Reused for each curve's projected points.
    points: Vec<Vec2<f32>>,
    /// One per dimension label and its text, reused from frame to frame.
    labels: Vec<(OverlayText, String)>,
}

impl SketchOverlay {
    /// `region` filled in `tint`; nothing when a point of it cannot be projected.
    fn region(&mut self, overlay: &mut Overlay, projection: &Projection, region: &SketchRegion, tint: RGBA) {
        self.points.clear();
        for &p in &region.filled.points {
            let Some(p) = projection.point(p) else { return };
            self.points.push(p);
        }
        overlay.fill(&self.points, &region.filled.triangles, tint);
    }

    /// Draws in levels: the lines, then panels under the labels and icons,
    /// then their text and strokes, so they read over the model as well as
    /// over the background.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        overlay: &mut Overlay,
        camera: &OrbitCamera,
        viewport: Rect2D,
        doc: &Document,
        display: &Display,
        highlights: Highlights,
        edited: Option<&EditedSketch>,
        scale_factor: f32,
    ) {
        let skip = edited.and_then(|e| e.feature);
        let idle: Vec<_> = (doc.features().iter().take(doc.rollback()))
            .filter(|f| matches!(f.kind, FeatureKind::Sketch(_)) && Some(f.id) != skip)
            .filter_map(|f| Some((f.id, doc.sketch(f.id)?, doc.frame(f.id)?)))
            .collect();
        for &(id, sketch, frame) in &idle {
            let projection = Projection::new(camera, viewport, frame);
            for region in doc.regions(id) {
                let item = Selected::Region(id, region.name.clone());
                let tint = match () {
                    _ if highlights.hover == Some(&item) => HOVERED_REGION,
                    _ if highlights.selection.contains(&item) => SELECTED_REGION,
                    _ => continue,
                };
                self.region(overlay, &projection, region, tint);
            }
            for (id, entity) in sketch.entities() {
                if !matches!(entity, Entity::Point { .. }) && !sketch.is_reference(id) {
                    self.curve(overlay, &projection, sketch, id, Stroke::solid(IDLE, 1.0));
                }
            }
        }
        let Some(edited) = edited else { return };
        let projection = Projection::new(camera, viewport, edited.frame);
        let highlight = |item: Item| {
            if edited.hovered == Some(&item) {
                Some(HOVERED)
            } else if edited.selected.contains(&item) {
                Some(SELECTED)
            } else {
                None
            }
        };
        for region in edited.regions {
            let item = Item::Region(region.name.clone());
            let tint = match () {
                _ if edited.hovered == Some(&item) => HOVERED_REGION,
                _ if edited.selected.contains(&item) => SELECTED_REGION,
                _ => continue,
            };
            self.region(overlay, &projection, region, tint);
        }
        let sketch = edited.sketch;
        // References nothing uses are the model's edges and corners on the
        // plane, shown only under the pointer.
        let mut unused: BTreeSet<EntityId> = BTreeSet::new();
        for id in sketch.unused_references() {
            unused.insert(id);
            unused.extend(sketch.entity(id).map(Entity::points).unwrap_or_default());
        }
        let shown = |id: EntityId| !sketch.is_handle(id) && (!unused.contains(&id) || highlight(Item::Entity(id)).is_some());
        let conflicting: BTreeSet<EntityId> = (edited.conflicts.iter())
            .filter_map(|&c| sketch.constraint(c))
            .flat_map(|c| c.entities())
            .flat_map(|id| std::iter::once(id).chain(sketch.entity(id).map(Entity::points).unwrap_or_default()))
            .collect();
        let color = |id: EntityId| {
            highlight(Item::Entity(id)).unwrap_or(match edited.moving.contains(&id) {
                _ if conflicting.contains(&id) => CONFLICT,
                true => FREE,
                false if sketch.is_reference(id) || (id != Sketch::ORIGIN && sketch.is_fixed(id)) => REFERENCE,
                false => DEFINED,
            })
        };
        let marks = marks(sketch, edited.frame, camera, viewport, scale_factor);
        // Each label's text and size, before anything is drawn around it.
        let mut sizes = Vec::new();
        for mark in &marks {
            let (MarkShape::Label { .. }, Some(constraint)) = (mark.shape, sketch.constraint(mark.constraint)) else { continue };
            if self.labels.len() == sizes.len() {
                let mut text = OverlayText::new(FontSize::Small, VALUE);
                text.layout.tabular_digits = true;
                self.labels.push((text, String::new()));
            }
            let (text, string) = &mut self.labels[sizes.len()];
            string.clear();
            match edited.editing {
                Some((id, Some(typed))) if id == mark.constraint => {
                    let _ = write!(string, "{typed}|");
                }
                _ => value_text(string, constraint, display),
            }
            sizes.push(overlay.measure(text, string));
        }
        let mark_color = |mark: &Mark| {
            let normal = if edited.conflicts.contains(&mark.constraint) { CONFLICT } else { MARK };
            highlight(Item::Constraint(mark.constraint)).unwrap_or(normal)
        };
        let padding = Vec2::new(PANEL_PADDING, PANEL_PADDING * 0.5) * scale_factor;
        for (id, entity) in sketch.entities() {
            if !matches!(entity, Entity::Point { .. }) && shown(id) {
                self.curve(overlay, &projection, sketch, id, Stroke::solid(color(id), 1.5));
            }
        }
        for (id, entity) in sketch.entities() {
            if let Entity::Point { at } = entity
                && shown(id)
                && let Some(p) = projection.point(*at)
            {
                overlay.arc(p, POINT * 0.5 * scale_factor, 0.0, TAU as f32, Stroke::solid(color(id), POINT * 2.0));
            }
        }
        let mut label = 0;
        for mark in &marks {
            let MarkShape::Label { measured, place } = mark.shape else { continue };
            let Some(constraint) = sketch.constraint(mark.constraint) else { continue };
            let gap = (sizes[label] + padding) * 0.5 + Vec2::new(GAP, GAP) * scale_factor;
            let diameter = matches!(constraint, Constraint::Diameter { .. });
            self.dimension(overlay, &projection, measured, place, mark.at, gap, diameter, Stroke::solid(mark_color(mark), 1.0));
            label += 1;
        }
        if let Some((at, snapped)) = edited.cursor
            && let Some(p) = projection.point(at)
        {
            for &guide in edited.guides {
                if let Some(from) = projection.point(guide) {
                    overlay.line(from, p, Stroke::dashed(HOVERED, 1.0, 4.0, 3.0));
                }
            }
            let color = if snapped { HOVERED } else { FREE };
            overlay.arc(p, SNAP * scale_factor, 0.0, TAU as f32, Stroke::solid(color, 1.0));
        }
        overlay.raise();
        let mut label = 0;
        for mark in &marks {
            let border = Stroke::solid(highlight(Item::Constraint(mark.constraint)).unwrap_or(PANEL_BORDER), 1.0);
            match mark.shape {
                MarkShape::Icon => {
                    let side = (ICON + 3.0) * 2.0 * scale_factor;
                    overlay.panel(mark.at, Vec2::new(side, side), 3.0, PANEL, border);
                }
                MarkShape::Label { .. } => {
                    let fill = match edited.editing {
                        Some((id, None)) if id == mark.constraint => SELECTED_TEXT,
                        _ => PANEL,
                    };
                    overlay.panel(mark.at, sizes[label] + padding, 4.0, fill, border);
                    label += 1;
                }
            }
        }
        overlay.raise();
        let mut label = 0;
        for mark in &marks {
            let Some(constraint) = sketch.constraint(mark.constraint) else { continue };
            match mark.shape {
                MarkShape::Icon => icon(overlay, constraint, mark.at, mark_color(mark), scale_factor),
                MarkShape::Label { .. } => {
                    let (text, string) = &mut self.labels[label];
                    text.color = match edited.editing {
                        Some((id, _)) if id == mark.constraint => HOVERED,
                        _ => highlight(Item::Constraint(mark.constraint)).unwrap_or(VALUE),
                    };
                    overlay.text(text, string, mark.at);
                    label += 1;
                }
            }
        }
    }

    /// A dimension's lines around its label at `label`, leaving the box
    /// `gap` (half its size) around the label free; a diameter's line
    /// runs across the whole curve.
    #[allow(clippy::too_many_arguments)]
    fn dimension(
        &mut self,
        overlay: &mut Overlay,
        projection: &Projection,
        measured: Measured,
        place: [f64; 2],
        label: Vec2<f32>,
        gap: Vec2<f32>,
        diameter: bool,
        stroke: Stroke,
    ) {
        let thin = Stroke::solid(stroke.color, 0.75);
        let shifted = |p: [f64; 2], d: [f64; 2], by: f64| [p[0] + d[0] * by, p[1] + d[1] * by];
        match measured {
            Measured::Span { from, to, along } => {
                // Extension lines from each end across `along` to the label's line.
                let left = [-along[1], along[0]];
                let across = |p: [f64; 2]| (place[0] - p[0]) * left[0] + (place[1] - p[1]) * left[1];
                let ends = [from, to].map(|p| (projection.point(p), projection.point(shifted(p, left, across(p)))));
                let [(Some(a), Some(a2)), (Some(b), Some(b2))] = ends else { return };
                overlay.line(a, a2, thin);
                overlay.line(b, b2, thin);
                arrows_around(overlay, a2, b2, label, gap, stroke);
            }
            Measured::Curve { center, radius } => {
                let d = [place[0] - center[0], place[1] - center[1]];
                let length = d[0].hypot(d[1]);
                let d = if length > 0.0 { [d[0] / length, d[1] / length] } else { [1.0, 0.0] };
                let (Some(c), Some(near), Some(far)) =
                    (projection.point(center), projection.point(shifted(center, d, radius)), projection.point(shifted(center, d, -radius)))
                else {
                    return;
                };
                overlay.arrow(c, near, ARROW, stroke);
                if length > radius {
                    leader(overlay, near, label, gap, stroke);
                }
                if diameter {
                    overlay.arrow(c, far, ARROW, stroke);
                }
            }
            Measured::Angle { at, from, sweep, .. } => {
                let radius = (place[0] - at[0]).hypot(place[1] - at[1]);
                self.points.clear();
                let count = ((CIRCLE_SEGMENTS as f64 * sweep / TAU).ceil() as usize).max(2);
                for i in 0..=count {
                    let angle = from + sweep * i as f64 / count as f64;
                    match projection.point(on_circle(at, radius, angle)) {
                        Some(p) => self.points.push(p),
                        None => return,
                    }
                }
                // The arc in runs outside the label's box, arrows at its ends.
                let outside = |p: Vec2<f32>| (p.x - label.x).abs() > gap.x || (p.y - label.y).abs() > gap.y;
                let mut run = 0;
                for i in 1..=self.points.len() {
                    if i == self.points.len() || !outside(self.points[i]) {
                        if i - run >= 2 {
                            overlay.polyline(&self.points[run..i], stroke);
                        }
                        run = i + 1;
                    }
                }
                let last = self.points.len() - 1;
                for (end, next) in [(0, 1), (last, last - 1)] {
                    if outside(self.points[end]) && outside(self.points[next]) {
                        overlay.arrow(self.points[next], self.points[end], ARROW, stroke);
                    }
                }
            }
        }
    }

    /// A line, circle or arc as a polyline on screen.
    /// Draws a curve of the sketch in `stroke`, dashed where it is construction.
    fn curve(&mut self, overlay: &mut Overlay, projection: &Projection, sketch: &Sketch, id: EntityId, stroke: Stroke) {
        self.points.clear();
        let stroke = match sketch.is_construction(id) {
            true => Stroke { dash: CONSTRUCTION_DASH[0], gap: CONSTRUCTION_DASH[1], ..stroke },
            false => stroke,
        };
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

/// How far from `center` toward `d` a line leaves the box `gap` (half its
/// size) around it.
fn box_exit(d: Vec2<f32>, gap: Vec2<f32>) -> f32 {
    let x = if d.x != 0.0 { gap.x / d.x.abs() } else { f32::INFINITY };
    let y = if d.y != 0.0 { gap.y / d.y.abs() } else { f32::INFINITY };
    x.min(y)
}

/// A dimension line from `a` to `b` with arrows at both ends, broken around
/// the label's box; a label past an end gets a line out to it.
fn arrows_around(overlay: &mut Overlay, a: Vec2<f32>, b: Vec2<f32>, label: Vec2<f32>, gap: Vec2<f32>, stroke: Stroke) {
    let along = b - a;
    let length = along.len();
    if length < 1.0 {
        return;
    }
    let d = along * (1.0 / length);
    let t = (label.x - a.x) * d.x + (label.y - a.y) * d.y;
    let g = box_exit(d, gap);
    if t - g > 0.0 && t + g < length {
        overlay.arrow(a + d * (t - g), a, ARROW, stroke);
        overlay.arrow(a + d * (t + g), b, ARROW, stroke);
        return;
    }
    let middle = (a + b) * 0.5;
    overlay.arrow(middle, a, ARROW, stroke);
    overlay.arrow(middle, b, ARROW, stroke);
    if t + g < 0.0 {
        overlay.line(a, a + d * (t + g), stroke);
    } else if t - g > length {
        overlay.line(b, a + d * (t - g), stroke);
    }
}

/// A line from `from` to the edge of the label's box.
fn leader(overlay: &mut Overlay, from: Vec2<f32>, label: Vec2<f32>, gap: Vec2<f32>, stroke: Stroke) {
    let to = label - from;
    let length = to.len();
    if length < 1.0 {
        return;
    }
    let d = to * (1.0 / length);
    let reach = length - box_exit(d, gap);
    if reach > 0.0 {
        overlay.line(from, from + d * reach, stroke);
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

/// A geometric constraint's icon around `at`.
fn icon(overlay: &mut Overlay, constraint: &Constraint, at: Vec2<f32>, color: RGBA, scale_factor: f32) {
    if let Some(shape) = constraint_icon(constraint) {
        overlay.icon(shape, at, ICON * scale_factor, color);
    }
}

/// The icon a geometric constraint's mark shows; none for a dimension.
fn constraint_icon(constraint: &Constraint) -> Option<&'static [IconStroke]> {
    Some(match constraint {
        Constraint::Horizontal(_) => HORIZONTAL,
        Constraint::Vertical(_) => VERTICAL,
        Constraint::Coincident(..) => COINCIDENT,
        Constraint::PointOnLine(..) => POINT_ON_LINE,
        Constraint::PointOnCurve(..) => POINT_ON_CURVE,
        Constraint::Parallel(..) => PARALLEL,
        Constraint::Perpendicular(..) => PERPENDICULAR,
        Constraint::Tangent { .. } => TANGENT,
        Constraint::Concentric(..) => CONCENTRIC,
        Constraint::Equal(..) => EQUAL,
        Constraint::Symmetric { .. } => SYMMETRIC,
        Constraint::Midpoint(..) => MIDPOINT,
        _ => return None,
    })
}

/// The icon of a constraint tool: its constraint's mark.
pub fn constraint_kind_icon(kind: ConstraintKind) -> &'static [IconStroke] {
    match kind {
        ConstraintKind::Horizontal => HORIZONTAL,
        ConstraintKind::Vertical => VERTICAL,
        ConstraintKind::Coincident => COINCIDENT,
        ConstraintKind::Parallel => PARALLEL,
        ConstraintKind::Perpendicular => PERPENDICULAR,
        ConstraintKind::Tangent => TANGENT,
        ConstraintKind::Equal => EQUAL,
        ConstraintKind::Concentric => CONCENTRIC,
        ConstraintKind::Midpoint => MIDPOINT,
        ConstraintKind::Symmetric => SYMMETRIC,
    }
}

const HORIZONTAL: &[IconStroke] = &[IconStroke::Line([-1.0, 0.0], [1.0, 0.0])];
const VERTICAL: &[IconStroke] = &[IconStroke::Line([0.0, -1.0], [0.0, 1.0])];
const COINCIDENT: &[IconStroke] = &[IconStroke::Dot { center: [0.0, 0.0], radius: 1.0 }];
const POINT_ON_LINE: &[IconStroke] = &[
    IconStroke::Line([-1.0, 0.6], [1.0, 0.6]),
    IconStroke::Dot { center: [0.0, -0.1], radius: 0.7 },
];
const POINT_ON_CURVE: &[IconStroke] = &[
    IconStroke::Arc { center: [0.0, 1.6], radius: 1.4, start: -2.3, sweep: 1.6 },
    IconStroke::Dot { center: [0.0, 0.0], radius: 0.7 },
];
const PARALLEL: &[IconStroke] = &[
    IconStroke::Line([-0.9, 1.0], [-0.1, -1.0]),
    IconStroke::Line([0.1, 1.0], [0.9, -1.0]),
];
const PERPENDICULAR: &[IconStroke] = &[
    IconStroke::Line([-1.0, 1.0], [1.0, 1.0]),
    IconStroke::Line([0.0, 1.0], [0.0, -1.0]),
];
const TANGENT: &[IconStroke] = &[
    IconStroke::Ring { center: [0.0, -0.2], radius: 0.8 },
    IconStroke::Line([-1.0, 0.6], [1.0, 0.6]),
];
const CONCENTRIC: &[IconStroke] = &[
    IconStroke::Ring { center: [0.0, 0.0], radius: 1.0 },
    IconStroke::Ring { center: [0.0, 0.0], radius: 0.4 },
];
const EQUAL: &[IconStroke] = &[
    IconStroke::Line([-1.0, -0.4], [1.0, -0.4]),
    IconStroke::Line([-1.0, 0.4], [1.0, 0.4]),
];
const SYMMETRIC: &[IconStroke] = &[
    IconStroke::Line([-0.3, -1.0], [-1.0, 0.0]),
    IconStroke::Line([-1.0, 0.0], [-0.3, 1.0]),
    IconStroke::Line([0.3, -1.0], [1.0, 0.0]),
    IconStroke::Line([1.0, 0.0], [0.3, 1.0]),
];
const MIDPOINT: &[IconStroke] = &[
    IconStroke::Line([-1.0, 0.0], [1.0, 0.0]),
    IconStroke::Line([-1.0, -0.6], [-1.0, 0.6]),
    IconStroke::Line([1.0, -0.6], [1.0, 0.6]),
    IconStroke::Dot { center: [0.0, 0.0], radius: 0.6 },
];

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
        self.camera.project(self.viewport, self.world([x, y]))
    }

    fn world(&self, [x, y]: [f64; 2]) -> Vec3 {
        self.frame.transform_point(Vec3::new(x, y, 0.0))
    }

    /// How long a physical pixel is at `at`, in the sketch's millimetres
    /// (its frame is rigid).
    fn millimetres_per_pixel(&self, at: [f64; 2]) -> f64 {
        self.camera.world_per_pixel(self.viewport.extent.height, self.world(at))
    }
}

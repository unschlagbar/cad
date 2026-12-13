//! Sketch mode: editing one sketch on its plane. A tool places points with
//! clicks, snapped to what lies near the cursor, and each finished curve is
//! one undo step; without a tool a click selects and a drag moves a point.
//! The document holds the sketch; this holds what is drawn toward the cursor.

use std::{
    collections::BTreeSet,
    fmt::Write,
    time::{Duration, Instant},
};

use iron_oxide::ui::parse_number;
use winit::{
    dpi::PhysicalPosition,
    event::{ElementState, KeyEvent},
    keyboard::{Key, NamedKey},
};

use super::{App, redraw::RedrawFlags};
use crate::{
    doc::{Command, Document, Feature, FeatureId, FeatureKind, Recipe, Selected, SketchFeature, SketchPlane},
    kernel::Element,
    math::{Transform, Vec3, ray_plane},
    render::{EditedSketch, Renderer, sketch_marks},
    ui,
    sketch::{Anchor, Constraint, ConstraintId, Entity, EntityId, Item, Refused, Sketch},
};

/// Two clicks on one item within this are a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// The drawing tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SketchTool {
    /// Lines from point to point, each starting where the last ended.
    Line,
    /// A centre, then a point on the circle.
    Circle,
    /// A centre, the start, then the end's direction, counter-clockwise.
    Arc,
    /// Two opposite corners.
    Rectangle,
}

impl SketchTool {
    pub fn name(self) -> &'static str {
        match self {
            Self::Line => "Line",
            Self::Circle => "Circle",
            Self::Arc => "Arc",
            Self::Rectangle => "Rectangle",
        }
    }

    /// The clicks one curve takes.
    fn clicks(self) -> usize {
        match self {
            Self::Line | Self::Circle | Self::Rectangle => 2,
            Self::Arc => 3,
        }
    }
}

pub struct SketchMode {
    /// The sketch's feature; `None` until its first curve is drawn.
    pub feature: Option<FeatureId>,
    pub plane: SketchPlane,
    /// From the sketch's plane to the world.
    pub frame: Transform,
    pub tool: Option<SketchTool>,
    /// The points the running tool has placed.
    placed: Vec<Anchor>,
    /// The sketch as the document holds it.
    base: Sketch,
    /// What can still move in `base`.
    base_moving: BTreeSet<EntityId>,
    /// `base` with the tool's next curve drawn to the cursor.
    shown: Option<Sketch>,
    /// What points snap to of the model on the sketch's plane: vertices
    /// and straight edges' middles, then the edges' segments.
    model_points: Vec<[f64; 2]>,
    model_edges: Vec<[[f64; 2]; 2]>,
    /// Where a click would put a point, and whether it snapped.
    pub cursor: Option<([f64; 2], bool)>,
    cursor_anchor: Option<Anchor>,
    /// What a click would select: a constraint's mark before an entity.
    pub hovered: Option<Item>,
    pub selected: Vec<Item>,
    /// A dimension whose value is being typed, and the text so far.
    editing: Option<(ConstraintId, String)>,
    /// The last click without a tool, for double clicks.
    last_click: Option<(Item, Instant)>,
    /// Where the hovered dimension's label stands.
    hovered_label: Option<[f64; 2]>,
    /// The pointer in the plane, unsnapped, and how near snaps.
    pointer: Option<[f64; 2]>,
    reach: f64,
    /// What can still move in what is shown.
    pub moving: BTreeSet<EntityId>,
    drag: Option<Drag>,
}

/// A press on a point or a dimension's label, which drags it once the
/// pointer moves.
struct Drag {
    what: Dragged,
    /// The sketch before the drag.
    start: Sketch,
    /// Where the press was, and whether the pointer has left it.
    from: [f64; 2],
    moved: bool,
}

enum Dragged {
    Point(EntityId),
    /// A label, held at `grab` from the pointer.
    Label { constraint: ConstraintId, grab: [f64; 2] },
}

impl SketchMode {
    /// Edits the sketch of `feature`, or a new one on `plane`.
    pub fn new(doc: &Document, feature: Option<FeatureId>, plane: SketchPlane, frame: Transform) -> Self {
        let mut mode = Self {
            feature,
            plane,
            frame,
            tool: None,
            placed: Vec::new(),
            base: Sketch::new(),
            base_moving: BTreeSet::new(),
            shown: None,
            model_points: Vec::new(),
            model_edges: Vec::new(),
            cursor: None,
            cursor_anchor: None,
            hovered: None,
            selected: Vec::new(),
            editing: None,
            last_click: None,
            hovered_label: None,
            pointer: None,
            reach: 0.0,
            moving: BTreeSet::new(),
            drag: None,
        };
        mode.refresh(doc);
        mode
    }

    /// Takes the document's sketch after it changed; false when the sketch
    /// is gone (an undo before it).
    pub fn refresh(&mut self, doc: &Document) -> bool {
        if self.drag.is_some() {
            return true;
        }
        let Some(id) = self.feature else {
            self.set_base(Sketch::new());
            return true;
        };
        let Some(Feature { kind: FeatureKind::Sketch(feature), .. }) = doc.feature(id) else {
            return false;
        };
        if let Some(frame) = doc.frame(id) {
            self.frame = frame;
        }
        self.plane = feature.plane.clone();
        let sketch = feature.sketch.clone();
        let exists = |item: &Item| match *item {
            Item::Entity(id) => sketch.entity(id).is_some(),
            Item::Constraint(id) => sketch.constraint(id).is_some(),
        };
        self.selected.retain(exists);
        self.editing.take_if(|(id, _)| !exists(&Item::Constraint(*id)));
        self.placed.retain(|anchor| match *anchor {
            Anchor::Point(p) | Anchor::On { curve: p, .. } => sketch.entity(p).is_some(),
            Anchor::Free(_) => true,
        });
        self.set_base(sketch);
        true
    }

    fn set_base(&mut self, sketch: Sketch) {
        self.base_moving = sketch.freedom().moving;
        self.base = sketch;
        self.update_shown();
    }

    /// What is shown: the sketch, with the running tool's next curve.
    pub fn shown(&self) -> &Sketch {
        self.shown.as_ref().unwrap_or(&self.base)
    }

    /// The cursor at `at` in the sketch's plane, `None` off the viewport;
    /// `reach` is how near a point or curve snaps, and `mark` the constraint
    /// whose mark is under it, with where its label stands if it is a
    /// dimension. True when what is shown changed.
    pub fn hover(&mut self, at: Option<[f64; 2]>, reach: f64, mark: Option<(ConstraintId, Option<[f64; 2]>)>) -> bool {
        let before = (self.cursor, self.hovered);
        self.pointer = at;
        self.reach = reach;
        self.hovered_label = mark.and_then(|(_, place)| place);
        let mark = mark.map(|(id, _)| id);
        match at {
            Some(at) => {
                let mut anchor = self.base.anchor(at, reach, &[]);
                self.hovered = (mark.map(Item::Constraint)).or(self.base.nearest(at, reach, &[]).map(Item::Entity));
                // A point of the model before a curve of the sketch, an edge of it after.
                let distance = |p: &[f64; 2]| (p[0] - at[0]).hypot(p[1] - at[1]);
                let nearest = |points: &mut dyn Iterator<Item = [f64; 2]>| {
                    points.filter(|p| distance(p) <= reach).min_by(|a, b| distance(a).total_cmp(&distance(b)))
                };
                if !matches!(anchor, Anchor::Point(_))
                    && let Some(vertex) = nearest(&mut self.model_points.iter().copied())
                {
                    anchor = Anchor::Free(vertex);
                } else if anchor == Anchor::Free(at)
                    && let Some(on) = nearest(&mut self.model_edges.iter().map(|&[a, b]| closest_on_segment(a, b, at)))
                {
                    anchor = Anchor::Free(on);
                }
                let snapped = !matches!(anchor, Anchor::Free(p) if p == at);
                self.cursor = Some((self.base.anchor_at(anchor).unwrap_or(at), snapped));
                self.cursor_anchor = Some(anchor);
            }
            None => {
                self.cursor = None;
                self.cursor_anchor = None;
                self.hovered = None;
            }
        }
        if self.tool.is_some() {
            self.update_shown();
            return true;
        }
        (self.cursor, self.hovered) != before
    }

    /// Draws the running tool's curve from the placed points to the cursor.
    fn update_shown(&mut self) {
        let next = match (self.tool, self.cursor_anchor) {
            (Some(tool), Some(cursor)) if !self.placed.is_empty() => {
                let mut anchors = self.placed.clone();
                anchors.push(cursor);
                draw(&self.base, tool, &anchors)
            }
            _ => None,
        };
        let shown = next.as_ref().unwrap_or(&self.base);
        let mut moving = self.base_moving.clone();
        moving.extend(shown.entities().map(|(id, _)| id).filter(|id| self.base.entity(*id).is_none()));
        self.moving = moving;
        self.shown = next;
    }

    pub fn set_tool(&mut self, tool: Option<SketchTool>) {
        self.tool = tool;
        self.placed.clear();
        self.update_shown();
    }

    /// A left click at `now`: the running tool places a point, else what is
    /// hovered is selected (`toggle` adds or removes it), and a double click
    /// on a dimension starts typing its value. Returns a finished curve's
    /// sketch to commit.
    pub fn click(&mut self, toggle: bool, now: Instant) -> Option<Sketch> {
        let Some(tool) = self.tool else {
            let double = matches!((self.hovered, self.last_click), (Some(item), Some((last, at))) if item == last && now - at <= DOUBLE_CLICK);
            self.last_click = self.hovered.map(|item| (item, now));
            if let (true, Some(Item::Constraint(id))) = (double, self.hovered)
                && self.base.constraint(id).is_some_and(|c| c.value().is_some())
            {
                self.editing = Some((id, String::new()));
                return None;
            }
            match (self.hovered, toggle) {
                (Some(id), true) => match self.selected.iter().position(|&s| s == id) {
                    Some(i) => drop(self.selected.remove(i)),
                    None => self.selected.push(id),
                },
                (Some(id), false) => self.selected = vec![id],
                (None, true) => {}
                (None, false) => self.selected.clear(),
            }
            return None;
        };
        let anchor = self.cursor_anchor?;
        self.placed.push(anchor);
        if self.placed.len() < tool.clicks() {
            self.update_shown();
            return None;
        }
        let drawn = draw(&self.base, tool, &self.placed);
        self.placed.clear();
        let sketch = drawn?;
        // A line goes on from where it ended.
        if tool == SketchTool::Line
            && let Some(end) = last_point(&sketch)
        {
            self.placed.push(Anchor::Point(end));
        }
        Some(sketch)
    }

    /// A press without a tool on the hovered point or dimension label,
    /// which drags it once the pointer moves; false when neither is hovered.
    pub fn start_drag(&mut self) -> bool {
        let Some(from) = self.pointer.filter(|_| self.tool.is_none()) else { return false };
        let what = match self.hovered {
            Some(Item::Entity(id)) if id != Sketch::ORIGIN && self.base.point(id).is_some() => Dragged::Point(id),
            Some(Item::Constraint(constraint)) => match self.hovered_label {
                Some(place) => Dragged::Label { constraint, grab: [place[0] - from[0], place[1] - from[1]] },
                None => return false,
            },
            _ => return false,
        };
        self.drag = Some(Drag { what, start: self.base.clone(), from, moved: false });
        true
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Whether the drag moves a point, which the features on the sketch follow.
    pub fn drags_point(&self) -> bool {
        matches!(self.drag, Some(Drag { what: Dragged::Point(_), .. }))
    }

    /// Whether the pointer has moved since the press: a press it never left
    /// is a click.
    pub fn drag_moved(&self) -> bool {
        self.drag.as_ref().is_some_and(|drag| drag.moved)
    }

    /// The sketch with the dragged point or label moved toward `at`; `None`
    /// while the pointer stays within half the snap reach of the press.
    pub fn drag_to(&mut self, at: [f64; 2]) -> Option<Sketch> {
        let drag = self.drag.as_mut()?;
        if !drag.moved && (at[0] - drag.from[0]).hypot(at[1] - drag.from[1]) < self.reach * 0.5 {
            return None;
        }
        drag.moved = true;
        let mut sketch = drag.start.clone();
        let moved = match drag.what {
            Dragged::Point(point) => sketch.drag(point, at),
            Dragged::Label { constraint, grab } => sketch.place_label(constraint, [at[0] + grab[0], at[1] + grab[1]]),
        };
        if !moved {
            return None;
        }
        self.shown = Some(sketch.clone());
        Some(sketch)
    }

    /// What of the model lies on the sketch's plane, in its coordinates,
    /// for points to snap to: points, then segments of edges.
    pub fn set_model_snaps(&mut self, points: Vec<[f64; 2]>, edges: Vec<[[f64; 2]; 2]>) {
        self.model_points = points;
        self.model_edges = edges;
    }

    /// Ends a drag; the document then holds the result, or the sketch as it was.
    pub fn end_drag(&mut self, doc: &Document) {
        self.drag = None;
        self.refresh(doc);
    }

    /// Esc: ends the running curve, then the tool, then the selection.
    /// False when there was nothing to end, and the mode itself ends.
    pub fn back(&mut self) -> bool {
        if self.editing.is_some() {
            self.editing = None;
        } else if !self.placed.is_empty() {
            self.placed.clear();
        } else if self.tool.is_some() {
            self.tool = None;
        } else if !self.selected.is_empty() {
            self.selected.clear();
        } else {
            return false;
        }
        self.update_shown();
        true
    }

    /// The sketch without the selected entities and constraints.
    pub fn removing_selected(&mut self) -> Option<Sketch> {
        if self.selected.is_empty() {
            return None;
        }
        let mut sketch = self.base.clone();
        let constraints: Vec<ConstraintId> = (self.selected.iter())
            .filter_map(|item| match *item {
                Item::Constraint(id) => Some(id),
                Item::Entity(_) => None,
            })
            .collect();
        sketch.unconstrain(&constraints);
        sketch.remove(&self.selected_entities());
        self.selected.clear();
        Some(sketch)
    }

    fn selected_entities(&self) -> Vec<EntityId> {
        (self.selected.iter())
            .filter_map(|item| match *item {
                Item::Entity(id) => Some(id),
                Item::Constraint(_) => None,
            })
            .collect()
    }

    /// The constraints the selected entities can take.
    pub fn offered(&self) -> Vec<Constraint> {
        self.base.offered(&self.selected_entities())
    }

    /// The sketch with `constraint` added.
    pub fn constrained(&mut self, constraint: Constraint) -> Result<Sketch, Refused> {
        let mut sketch = self.base.clone();
        sketch.constrain(constraint)?;
        self.selected.clear();
        Ok(sketch)
    }

    /// `D`: the sketch with the dimension that measures the selection, whose
    /// value is then typed; `None` when the selection takes none.
    pub fn dimensioned(&mut self) -> Option<Result<Sketch, Refused>> {
        let dimension = self.base.dimension(&self.selected_entities())?;
        let mut sketch = self.base.clone();
        Some(sketch.constrain(dimension).map(|id| {
            self.selected.clear();
            self.editing = Some((id, String::new()));
            sketch
        }))
    }

    /// The dimension being typed, its constraint and the text so far.
    pub fn editing(&self) -> Option<(&Constraint, &str)> {
        let (id, text) = self.editing.as_ref()?;
        Some((self.base.constraint(*id)?, text))
    }

    pub fn type_text(&mut self, text: &str) {
        if let Some((_, typed)) = &mut self.editing {
            typed.push_str(text);
        }
    }

    pub fn backspace(&mut self) {
        if let Some((_, typed)) = &mut self.editing {
            typed.pop();
        }
    }

    /// Ends typing: the sketch with the dimension at `value`, `None` for no
    /// change.
    pub fn finish_editing(&mut self, value: Option<f64>) -> Option<Result<Sketch, Refused>> {
        let (id, _) = self.editing.take()?;
        let mut sketch = self.base.clone();
        Some(sketch.set_value(id, value?).map(|()| sketch))
    }

    /// The command that makes the document hold `sketch`: its feature
    /// changed, or the feature added at the rollback marker.
    pub fn command(&mut self, doc: &mut Document, sketch: Sketch) -> Command {
        let kind = FeatureKind::Sketch(SketchFeature { plane: self.plane.clone(), sketch });
        match self.feature {
            Some(id) => Command::SetFeatures(vec![Feature { id, kind }]),
            None => {
                let feature = doc.new_feature(kind);
                self.feature = Some(feature.id);
                doc.adding(vec![feature])
            }
        }
    }

    /// What the renderer draws of the sketch.
    pub fn edited(&self) -> EditedSketch<'_> {
        EditedSketch {
            sketch: self.shown(),
            frame: self.frame,
            feature: self.feature,
            moving: &self.moving,
            hovered: self.hovered,
            selected: &self.selected,
            cursor: self.cursor.filter(|_| self.tool.is_some()),
            editing: self.editing.as_ref().map(|(id, text)| (*id, text.as_str())),
        }
    }

    /// What the status line says while sketching.
    pub fn write_status(&self, t: &mut String, separator: &str) -> std::fmt::Result {
        write!(t, "Sketch{separator}")?;
        if let Some((constraint, _)) = self.editing() {
            return write!(t, "{}{separator}Type the value{separator}Enter set{separator}Esc keep", constraint.name());
        }
        match self.tool {
            Some(tool) => {
                let step = match (tool, self.placed.len()) {
                    (SketchTool::Line, 0) => "Click the start",
                    (SketchTool::Line, _) => "Click the next point",
                    (SketchTool::Circle, 0) | (SketchTool::Arc, 0) => "Click the centre",
                    (SketchTool::Circle, _) => "Click the radius",
                    (SketchTool::Arc, 1) => "Click the start",
                    (SketchTool::Arc, _) => "Click the end",
                    (SketchTool::Rectangle, 0) => "Click a corner",
                    (SketchTool::Rectangle, _) => "Click the opposite corner",
                };
                let back = match self.placed.is_empty() {
                    true => "Esc ends the tool",
                    false => "Esc ends the curve",
                };
                write!(t, "{}{separator}{step}{separator}{back}", tool.name())
            }
            None if self.drag_moved() => match self.drags_point() {
                true => write!(t, "Drag the point{separator}Esc cancel"),
                false => write!(t, "Drag the label{separator}Esc cancel"),
            },
            None => {
                if !self.selected.is_empty() {
                    write!(t, "{} selected{separator}X delete{separator}", self.selected.len())?;
                }
                write!(
                    t,
                    "L line{separator}C circle{separator}A arc{separator}R rectangle{separator}D dimension{separator}Shift+C constrain{separator}Click select{separator}Drag a point or label{separator}Double-click a dimension to type it{separator}Tab or Esc leave"
                )
            }
        }
    }
}

/// `base` with `tool`'s curve through `anchors`, or `None` where they make none.
fn draw(base: &Sketch, tool: SketchTool, anchors: &[Anchor]) -> Option<Sketch> {
    let mut sketch = base.clone();
    let at = |i: usize| sketch.anchor_at(anchors[i]);
    match tool {
        SketchTool::Line => {
            sketch.draw_line(anchors[0], anchors[1])?;
        }
        SketchTool::Circle => {
            let (c, p) = (at(0)?, at(1)?);
            sketch.draw_circle(anchors[0], (p[0] - c[0]).hypot(p[1] - c[1]))?;
        }
        SketchTool::Arc if anchors.len() == 2 => {
            // Before the end is placed: the circle it lies on.
            let (c, p) = (at(0)?, at(1)?);
            sketch.draw_circle(anchors[0], (p[0] - c[0]).hypot(p[1] - c[1]))?;
        }
        SketchTool::Arc => {
            sketch.draw_arc(anchors[0], anchors[1], anchors[2])?;
        }
        SketchTool::Rectangle => {
            sketch.draw_rectangle(anchors[0], anchors[1])?;
        }
    }
    Some(sketch)
}

/// The point nearest `at` on the segment from `a` to `b`.
fn closest_on_segment(a: [f64; 2], b: [f64; 2], at: [f64; 2]) -> [f64; 2] {
    let d = [b[0] - a[0], b[1] - a[1]];
    let length = d[0] * d[0] + d[1] * d[1];
    if length == 0.0 {
        return a;
    }
    let t = (((at[0] - a[0]) * d[0] + (at[1] - a[1]) * d[1]) / length).clamp(0.0, 1.0);
    [a[0] + d[0] * t, a[1] + d[1] * t]
}

/// The end point of the newest line.
fn last_point(sketch: &Sketch) -> Option<EntityId> {
    sketch.entities().filter_map(|(_, e)| match e {
        Entity::Line { end, .. } => Some(*end),
        _ => None,
    }).last()
}

/// How near the cursor a point or curve snaps, in logical pixels.
const SNAP_REACH: f64 = 8.0;

impl App {
    /// Tab: enters a sketch on the selected flat face (its existing sketch,
    /// else a new one), or on the XY plane without a face selected; leaves
    /// the sketch being edited.
    pub(super) fn toggle_sketch(&mut self) {
        if self.sketching.is_some() {
            return self.leave_sketch();
        }
        let face = (self.selection.items().iter().rev()).find_map(|item| match *item {
            Selected::Element(body, Element::Face(face)) => Some((body, face)),
            _ => None,
        });
        let (feature, plane, frame) = match face {
            Some((body, face)) => {
                let (Some(face), Some(frame)) = (self.doc.face_ref(body, face), self.doc.face_frame(body, face)) else {
                    self.notice = Some("A sketch goes on a flat face".into());
                    return;
                };
                let existing = self.doc.features().iter().find(|f| match &f.kind {
                    FeatureKind::Sketch(SketchFeature { plane: SketchPlane::OnFace { face: on, .. }, .. }) => *on == face,
                    _ => false,
                });
                let feature = existing.map(|f| f.id);
                let frame = feature.and_then(|id| self.doc.frame(id)).unwrap_or(frame);
                (feature, SketchPlane::OnFace { face, fallback: frame }, frame)
            }
            None => (None, SketchPlane::Placed(Transform::IDENTITY), Transform::IDENTITY),
        };
        self.sketching = Some(SketchMode::new(&self.doc, feature, plane, frame));
        self.refresh_sketch_snaps();
        self.selection.clear();
        self.picking = false;
        self.pending_click = None;
        self.set_hover(None);
        // Straight at the plane, around the point of it nearest the view centre.
        let normal = frame.rotation.rotate(Vec3::Z);
        let mut to = self.view_animation.map_or(self.camera, |(_, to, _)| to);
        to.face(normal, frame.rotation.rotate(Vec3::X));
        to.target = to.target - normal * (to.target - frame.translation).dot(normal);
        self.set_view(to);
        self.redraw.mark(RedrawFlags::SELECTION | RedrawFlags::OVERLAY);
        self.refresh_hover();
    }

    /// Gives the sketch being edited what of the model lies on its plane:
    /// vertices, straight edges' middles and edges.
    pub(super) fn refresh_sketch_snaps(&mut self) {
        let Some(mode) = &self.sketching else { return };
        let Some(to_plane) = mode.frame.matrix().inverse() else { return };
        // Points of the model's faces on the plane, within a hundredth of the meshing tolerance.
        let near = self.doc.tolerance() * 0.01;
        let mut points = Vec::new();
        let mut edges = Vec::new();
        for body in self.doc.tops() {
            let (mesh, placement) = match &body.recipe {
                Recipe::Solid(solid) => (solid.source.mesh(self.doc.tolerance()), solid.transform.matrix()),
                Recipe::Boolean { .. } => match self.derived.shown(body.id) {
                    Some(shown) => (shown.mesh.clone(), Transform::IDENTITY.matrix()),
                    None => continue,
                },
            };
            let on_plane = |point: u32| {
                let local = to_plane.transform_point(placement.transform_point(mesh.points[point as usize]));
                (local.z.abs() <= near).then_some([local.x, local.y])
            };
            points.extend(mesh.vertices.iter().filter_map(|vertex| on_plane(vertex.point)));
            for edge in &mesh.edges {
                let Some(line) = edge.points.iter().map(|&p| on_plane(p)).collect::<Option<Vec<_>>>() else { continue };
                if let [a, b] = line[..] {
                    points.push([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]);
                }
                edges.extend(line.windows(2).map(|w| [w[0], w[1]]));
                if edge.closed && line.len() > 2 {
                    edges.push([line[line.len() - 1], line[0]]);
                }
            }
        }
        if let Some(mode) = &mut self.sketching {
            mode.set_model_snaps(points, edges);
        }
    }

    pub(super) fn leave_sketch(&mut self) {
        self.cancel_sketch_drag();
        if self.sketching.take().is_some() {
            self.redraw.mark(RedrawFlags::OVERLAY);
            self.refresh_hover();
        }
    }

    /// The cursor in the sketch's plane and how near it snaps, both in
    /// millimetres; `None` off the viewport or along the plane.
    fn sketch_cursor(&self, cursor: Option<PhysicalPosition<f64>>) -> Option<([f64; 2], f64)> {
        let mode = self.sketching.as_ref()?;
        let viewport = self.renderer.as_ref().and_then(Renderer::viewport)?;
        let (near, along) = self.camera.ray(viewport, [cursor?.x, cursor?.y])?;
        let normal = mode.frame.rotation.rotate(Vec3::Z);
        let world = ray_plane(near, along, mode.frame.translation, normal)?;
        let local = mode.frame.matrix().inverse()?.transform_point(world);
        let pixel = self.camera.world_per_pixel(viewport.extent.height, world);
        Some(([local.x, local.y], pixel * SNAP_REACH * self.ui.scale_factor as f64))
    }

    /// The pointer over the viewport while sketching: snapping, the tool's
    /// curve to the cursor, or the dragged point.
    pub(super) fn sketch_hover(&mut self, cursor: Option<PhysicalPosition<f64>>) {
        let at = self.sketch_cursor(cursor);
        let Some(mode) = &mut self.sketching else { return };
        if mode.dragging() {
            let Some(sketch) = at.and_then(|(at, _)| mode.drag_to(at)) else { return };
            if !mode.drags_point() {
                self.redraw.mark(RedrawFlags::OVERLAY);
                return;
            }
            let command = mode.command(&mut self.doc, sketch);
            let before = self.doc.mark();
            self.doc.preview(command);
            self.document_previewed(before);
            return;
        }
        let mark = self.sketch_mark(cursor);
        let Some(mode) = &mut self.sketching else { return };
        if mode.hover(at.map(|(at, _)| at), at.map_or(0.0, |(_, reach)| reach), mark) {
            self.redraw.mark(RedrawFlags::OVERLAY);
        }
    }

    /// A left press on the viewport while sketching: the tool places a
    /// point, else a point or a dimension's label starts a drag, or the
    /// hovered item is selected.
    pub(super) fn sketch_press(&mut self, toggle: bool) {
        let Some(mode) = &mut self.sketching else { return };
        if !toggle && mode.start_drag() {
            return;
        }
        let drawn = mode.click(toggle, Instant::now());
        self.redraw.mark(RedrawFlags::OVERLAY);
        if let Some(sketch) = drawn {
            self.commit_sketch(sketch);
        }
    }

    /// The release that ends a drag commits where the point or label went;
    /// after a press that never moved, it is a click.
    pub(super) fn sketch_release(&mut self) {
        let at = self.sketch_cursor(Some(self.cursor));
        let Some(mode) = &mut self.sketching else { return };
        if !mode.dragging() {
            return;
        }
        if !mode.drag_moved() {
            mode.end_drag(&self.doc);
            mode.click(false, Instant::now());
            self.redraw.mark(RedrawFlags::OVERLAY);
            return;
        }
        let previewed = !mode.drags_point() || self.doc.previewing();
        let moved = at.and_then(|(at, _)| mode.drag_to(at)).filter(|_| previewed);
        match moved {
            Some(sketch) => {
                let command = mode.command(&mut self.doc, sketch);
                self.commit(command);
            }
            None => self.cancel_sketch_drag(),
        }
        if let Some(mode) = &mut self.sketching {
            mode.end_drag(&self.doc);
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
    }

    /// Puts a dragged point or label back where it was.
    pub(super) fn cancel_sketch_drag(&mut self) {
        let Some(mode) = &self.sketching else { return };
        if !mode.dragging() {
            return;
        }
        let before = self.doc.mark();
        if mode.drags_point() && self.doc.cancel() {
            self.document_previewed(before);
        }
        if let Some(mode) = &mut self.sketching {
            mode.end_drag(&self.doc);
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
    }

    pub(super) fn sketch_tool(&mut self, tool: SketchTool) {
        let Some(mode) = &mut self.sketching else { return };
        let running = mode.tool == Some(tool);
        mode.set_tool((!running).then_some(tool));
        mode.selected.clear();
        self.redraw.mark(RedrawFlags::OVERLAY);
    }

    /// Esc while sketching, which leaves once nothing else is left to end.
    pub(super) fn sketch_back(&mut self) {
        if self.sketching.as_ref().is_some_and(SketchMode::dragging) {
            return self.cancel_sketch_drag();
        }
        match self.sketching.as_mut().map(SketchMode::back) {
            Some(true) => self.redraw.mark(RedrawFlags::OVERLAY),
            Some(false) => self.leave_sketch(),
            None => {}
        }
    }

    /// The constraint whose mark lies under `cursor`, with where its label
    /// stands if it is a dimension.
    fn sketch_mark(&self, cursor: Option<PhysicalPosition<f64>>) -> Option<(ConstraintId, Option<[f64; 2]>)> {
        let (mode, cursor) = (self.sketching.as_ref()?, cursor?);
        let viewport = self.renderer.as_ref().and_then(Renderer::viewport)?;
        let scale = self.ui.scale_factor;
        let marks = sketch_marks(mode.shown(), mode.frame, &self.camera, viewport, scale);
        let pixel = iron_oxide::primitives::Vec2::new(cursor.x as f32, cursor.y as f32);
        marks.iter().find(|mark| mark.contains(pixel, scale)).map(|mark| (mark.constraint, mark.place()))
    }

    /// `D`: dimensions the selection as it measures, and starts typing the value.
    pub(super) fn sketch_dimension(&mut self) {
        let Some(mode) = &mut self.sketching else { return };
        match mode.dimensioned() {
            Some(Ok(sketch)) => self.commit_sketch(sketch),
            Some(Err(refused)) => self.notice = Some(refusal(mode.shown(), "dimension", &refused)),
            None => self.notice = Some("D dimensions a line, two points, a point and a line, two lines or a curve".into()),
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
    }

    /// `Shift+C`: the constraints the selection can take, in a menu at the cursor.
    pub(super) fn sketch_constrain_menu(&mut self) {
        let Some(mode) = &self.sketching else { return };
        let offered = mode.offered();
        let entries = ui::constrain_menu(offered.iter().map(Constraint::name));
        self.sketch_offered = offered;
        self.open_menu(entries);
    }

    /// The `i`-th constraint the menu offered.
    pub(super) fn sketch_constrain(&mut self, i: usize) {
        let Some(constraint) = self.sketch_offered.get(i).cloned() else { return };
        let Some(mode) = &mut self.sketching else { return };
        match mode.constrained(constraint) {
            Ok(sketch) => self.commit_sketch(sketch),
            Err(refused) => self.notice = Some(refusal(mode.shown(), "constraint", &refused)),
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
    }

    /// A key while a dimension's value is typed: text, Backspace, Enter
    /// sets it (`5`, `12/2 + 3mm`, `30°`), Esc keeps the value. False for a
    /// key it does not take.
    pub(super) fn type_into_sketch(&mut self, key: &KeyEvent) -> bool {
        let Some(mode) = &mut self.sketching else { return false };
        let Some((constraint, typed)) = mode.editing().map(|(c, t)| (c.clone(), t.to_owned())) else { return false };
        if key.state != ElementState::Pressed {
            return !matches!(key.logical_key, Key::Named(NamedKey::Tab));
        }
        match &key.logical_key {
            Key::Named(NamedKey::Enter) => {
                let angle = matches!(constraint, Constraint::Angle { .. });
                let units = if angle { ui::angle_units() } else { ui::length_units(&self.display) };
                let value = match (typed.is_empty(), parse_number(&typed, &units)) {
                    (true, _) => None,
                    (false, Some(shown)) if angle => Some(shown.to_radians()),
                    (false, Some(shown)) => Some(self.display.unit.to_mm(shown)),
                    (false, None) => {
                        self.notice = Some(format!("{typed} is not a number"));
                        return true;
                    }
                };
                match mode.finish_editing(value) {
                    Some(Ok(sketch)) => self.commit_sketch(sketch),
                    Some(Err(refused)) => self.notice = Some(refusal(mode.shown(), "value", &refused)),
                    None => {}
                }
            }
            Key::Named(NamedKey::Backspace) => mode.backspace(),
            Key::Named(NamedKey::Escape) => {
                mode.back();
            }
            _ => match &key.text {
                Some(text) if !text.chars().any(char::is_control) => mode.type_text(text),
                _ => return false,
            },
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
        true
    }

    pub(super) fn sketch_delete(&mut self) {
        let Some(mode) = &mut self.sketching else { return };
        if let Some(sketch) = mode.removing_selected() {
            self.commit_sketch(sketch);
        }
    }

    fn commit_sketch(&mut self, sketch: Sketch) {
        let Some(mode) = &mut self.sketching else { return };
        let command = mode.command(&mut self.doc, sketch);
        self.commit(command);
    }
}

/// Why the sketch did not take a constraint, naming the constraints it
/// follows from or contradicts.
fn refusal(sketch: &Sketch, what: &str, refused: &Refused) -> String {
    let names = |ids: &[ConstraintId]| {
        let names: Vec<&str> = ids.iter().filter_map(|&id| sketch.constraint(id)).map(Constraint::name).collect();
        names.join(", ")
    };
    match refused {
        Refused::Invalid => format!("The {what} does not fit the selection"),
        Refused::Redundant(by) => format!("The {what} already follows from {}", names(by)),
        Refused::Conflicting(with) => format!("The {what} contradicts {}", names(with)),
        Refused::Unsolved => format!("No solution with that {what}"),
    }
}

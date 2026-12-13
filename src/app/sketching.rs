//! Sketch mode: editing one sketch on its plane. A tool places points with
//! clicks, snapped to what lies near the cursor, and each finished curve is
//! one undo step; without a tool a click selects and a drag moves a point.
//! The document holds the sketch; this holds what is drawn toward the cursor.

use std::{collections::BTreeSet, fmt::Write};

use winit::dpi::PhysicalPosition;

use super::{App, redraw::RedrawFlags};
use crate::{
    doc::{Command, Document, Feature, FeatureId, FeatureKind, Recipe, Selected, SketchFeature, SketchPlane},
    kernel::Element,
    math::{Transform, Vec3, ray_plane},
    render::{EditedSketch, Renderer},
    sketch::{Anchor, Entity, EntityId, Sketch},
};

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
    /// The model's vertices on the sketch's plane, which points snap to.
    model_points: Vec<[f64; 2]>,
    /// Where a click would put a point, and whether it snapped.
    pub cursor: Option<([f64; 2], bool)>,
    cursor_anchor: Option<Anchor>,
    pub hovered: Option<EntityId>,
    pub selected: Vec<EntityId>,
    /// What can still move in what is shown.
    pub moving: BTreeSet<EntityId>,
    /// A point being dragged, and the sketch before the drag.
    drag: Option<(EntityId, Sketch)>,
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
            cursor: None,
            cursor_anchor: None,
            hovered: None,
            selected: Vec::new(),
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
        self.selected.retain(|&e| sketch.entity(e).is_some());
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
    /// `reach` is how near a point or curve snaps. True when what is shown changed.
    pub fn hover(&mut self, at: Option<[f64; 2]>, reach: f64) -> bool {
        let before = (self.cursor, self.hovered);
        match at {
            Some(at) => {
                let mut anchor = self.base.anchor(at, reach, &[]);
                self.hovered = self.base.nearest(at, reach, &[]);
                // A vertex of the model before a curve of the sketch.
                if !matches!(anchor, Anchor::Point(_))
                    && let Some(&vertex) = (self.model_points.iter())
                        .filter(|p| (p[0] - at[0]).hypot(p[1] - at[1]) <= reach)
                        .min_by(|a, b| (a[0] - at[0]).hypot(a[1] - at[1]).total_cmp(&(b[0] - at[0]).hypot(b[1] - at[1])))
                {
                    anchor = Anchor::Free(vertex);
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

    /// A left click: the running tool places a point, else what is hovered
    /// is selected (`toggle` adds or removes it). Returns a finished curve's
    /// sketch to commit.
    pub fn click(&mut self, toggle: bool) -> Option<Sketch> {
        let Some(tool) = self.tool else {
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

    /// Starts dragging the hovered point, without a tool; false when no
    /// point is hovered.
    pub fn start_drag(&mut self) -> bool {
        match self.hovered {
            Some(id) if self.tool.is_none() && id != Sketch::ORIGIN && self.base.point(id).is_some() => {
                self.drag = Some((id, self.base.clone()));
                true
            }
            _ => false,
        }
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// The sketch with the dragged point moved toward `at`.
    pub fn drag_to(&mut self, at: [f64; 2]) -> Option<Sketch> {
        let (point, start) = self.drag.as_ref()?;
        let mut sketch = start.clone();
        if !sketch.drag(*point, at) {
            return None;
        }
        self.shown = Some(sketch.clone());
        Some(sketch)
    }

    /// The model's vertices that lie on the sketch's plane, in its
    /// coordinates, for points to snap to.
    pub fn set_model_points(&mut self, points: Vec<[f64; 2]>) {
        self.model_points = points;
    }

    /// Ends a drag; the document then holds the result, or the sketch as it was.
    pub fn end_drag(&mut self, doc: &Document) {
        self.drag = None;
        self.refresh(doc);
    }

    /// Esc: ends the running curve, then the tool, then the selection.
    /// False when there was nothing to end, and the mode itself ends.
    pub fn back(&mut self) -> bool {
        if !self.placed.is_empty() {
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

    /// The sketch without the selected entities.
    pub fn removing_selected(&mut self) -> Option<Sketch> {
        if self.selected.is_empty() {
            return None;
        }
        let mut sketch = self.base.clone();
        sketch.remove(&std::mem::take(&mut self.selected));
        Some(sketch)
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
        }
    }

    /// What the status line says while sketching.
    pub fn write_status(&self, t: &mut String, separator: &str) -> std::fmt::Result {
        write!(t, "Sketch{separator}")?;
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
            None if self.dragging() => write!(t, "Drag the point{separator}Esc cancel"),
            None => {
                if !self.selected.is_empty() {
                    write!(t, "{} selected{separator}X delete{separator}", self.selected.len())?;
                }
                write!(
                    t,
                    "L line{separator}C circle{separator}A arc{separator}R rectangle{separator}Click select{separator}Drag a point{separator}Tab or Esc leave"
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

    /// Gives the sketch being edited the model's vertices on its plane.
    pub(super) fn refresh_sketch_snaps(&mut self) {
        let Some(mode) = &self.sketching else { return };
        let Some(to_plane) = mode.frame.matrix().inverse() else { return };
        // Points of the model's faces on the plane, within a hundredth of the meshing tolerance.
        let near = self.doc.tolerance() * 0.01;
        let mut points = Vec::new();
        for body in self.doc.tops() {
            let (mesh, placement) = match &body.recipe {
                Recipe::Solid(solid) => (solid.source.mesh(self.doc.tolerance()), solid.transform.matrix()),
                Recipe::Boolean { .. } => match self.derived.shown(body.id) {
                    Some(shown) => (shown.mesh.clone(), Transform::IDENTITY.matrix()),
                    None => continue,
                },
            };
            for vertex in &mesh.vertices {
                let local = to_plane.transform_point(placement.transform_point(mesh.points[vertex.point as usize]));
                if local.z.abs() <= near {
                    points.push([local.x, local.y]);
                }
            }
        }
        if let Some(mode) = &mut self.sketching {
            mode.set_model_points(points);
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
            let command = mode.command(&mut self.doc, sketch);
            let before = self.doc.mark();
            self.doc.preview(command);
            self.document_previewed(before);
            return;
        }
        if mode.hover(at.map(|(at, _)| at), at.map_or(0.0, |(_, reach)| reach)) {
            self.redraw.mark(RedrawFlags::OVERLAY);
        }
    }

    /// A left press on the viewport while sketching: the tool places a
    /// point, else a point starts a drag or the hovered entity is selected.
    pub(super) fn sketch_press(&mut self, toggle: bool) {
        let Some(mode) = &mut self.sketching else { return };
        if !toggle && mode.start_drag() {
            return;
        }
        let drawn = mode.click(toggle);
        self.redraw.mark(RedrawFlags::OVERLAY);
        if let Some(sketch) = drawn {
            self.commit_sketch(sketch);
        }
    }

    /// The release that ends a drag commits where the point went.
    pub(super) fn sketch_release(&mut self) {
        let at = self.sketch_cursor(Some(self.cursor));
        let Some(mode) = &mut self.sketching else { return };
        if !mode.dragging() {
            return;
        }
        let moved = at.and_then(|(at, _)| mode.drag_to(at)).filter(|_| self.doc.previewing());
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

    /// Puts a dragged point back where it was.
    pub(super) fn cancel_sketch_drag(&mut self) {
        if !self.sketching.as_ref().is_some_and(SketchMode::dragging) {
            return;
        }
        let before = self.doc.mark();
        if self.doc.cancel() {
            self.document_previewed(before);
        }
        if let Some(mode) = &mut self.sketching {
            mode.end_drag(&self.doc);
        }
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

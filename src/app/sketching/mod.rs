//! Sketch mode: editing one sketch on its plane. A tool places points with
//! clicks, snapped to what lies near the cursor, and each finished curve is
//! one undo step; without a tool a click selects and a drag moves a point.
//! The document holds the sketch; `SketchMode` holds what is drawn toward
//! the cursor, and this side gives it the pointer, the keys and the commits.

mod mode;
mod references;

use std::time::Instant;

use iron_oxide::ui::parse_number;
use winit::{
    dpi::PhysicalPosition,
    event::{ElementState, KeyEvent},
    keyboard::{Key, NamedKey},
};

pub use mode::{Clicked, SketchMode, SketchTool, Tool};
use super::{App, redraw::RedrawFlags};
use crate::{
    doc::{FeatureKind, OriginPlane, Selected, SketchFeature, SketchPlane},
    kernel::Element,
    math::{Vec3, ray_plane},
    render::{Renderer, sketch_marks},
    sketch::{Constraint, ConstraintId, ConstraintKind, Item, Refused, Sketch},
    ui,
};

/// How near the cursor a point or curve snaps, in logical pixels.
pub(super) const SNAP_REACH: f64 = 8.0;

impl App {
    /// Tab: enters a sketch on the selected flat face (its existing sketch,
    /// else a new one), or on the selected origin plane, else the one facing
    /// the view most (its newest sketch, else a new one); leaves the sketch
    /// being edited.
    pub(super) fn toggle_sketch(&mut self) {
        if self.sketching.is_some() {
            return self.leave_sketch();
        }
        let on = (self.selection.items().iter().rev()).find(|item| matches!(item, Selected::Element(_, Element::Face(_)) | Selected::Plane(_)));
        let (feature, plane, frame) = match on.cloned() {
            Some(Selected::Element(body, Element::Face(face))) => {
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
            on => {
                // The selected origin plane, else the one facing the view
                // most, and its newest sketch.
                let forward = self.view.camera.forward();
                let facing = |plane: &OriginPlane| plane.frame().rotation.rotate(Vec3::Z).dot(forward).abs();
                let plane = match on {
                    Some(Selected::Plane(plane)) => plane,
                    _ => (OriginPlane::ALL.into_iter()).max_by(|a, b| facing(a).total_cmp(&facing(b))).expect("three planes"),
                };
                let frame = plane.frame();
                let existing = (self.doc.features().iter().take(self.doc.rollback()).rev()).find(|f| {
                    matches!(&f.kind, FeatureKind::Sketch(SketchFeature { plane: SketchPlane::Placed(on), .. }) if *on == frame)
                });
                (existing.map(|f| f.id), SketchPlane::Placed(frame), frame)
            }
        };
        self.view.before_sketch = Some((self.view.heading(), self.view.chosen_orthographic));
        self.sketching = Some(SketchMode::new(&self.doc, feature, plane, frame));
        self.refresh_sketch_snaps();
        self.selection.clear();
        self.clear_hover();
        // Straight at the plane, around the point of it nearest the view
        // centre, without perspective.
        let normal = frame.rotation.rotate(Vec3::Z);
        let mut to = self.view.heading();
        to.face(normal, frame.rotation.rotate(Vec3::X));
        to.target = to.target - normal * (to.target - frame.translation).dot(normal);
        self.look_straight(to);
        self.redraw.mark(RedrawFlags::SELECTION | RedrawFlags::OVERLAY);
        self.refresh_hover();
    }

    /// Leaves sketch mode and brings back the view from before it; the
    /// regions selected in it stay selected, for the tools that take them.
    pub(super) fn leave_sketch(&mut self) {
        self.cancel_sketch_drag();
        let Some(mode) = self.sketching.take() else { return };
        if let Some((before, chosen)) = self.view.before_sketch.take() {
            self.view.chosen_orthographic = chosen;
            self.set_view(before);
        }
        if let Some(feature) = mode.feature
            && self.selection.mode().picks_sheets()
        {
            let regions = (mode.selected.into_iter()).filter_map(|item| match item {
                Item::Region(name) => Some(Selected::Region(feature, name)),
                _ => None,
            });
            if self.selection.replace(regions) {
                self.redraw.mark(RedrawFlags::SELECTION);
            }
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
        self.refresh_hover();
    }

    /// The cursor in the sketch's plane and how near it snaps, both in
    /// millimetres; `None` off the viewport or along the plane.
    fn sketch_cursor(&self, cursor: Option<PhysicalPosition<f64>>) -> Option<([f64; 2], f64)> {
        let mode = self.sketching.as_ref()?;
        let viewport = self.renderer.as_ref().and_then(Renderer::viewport)?;
        let (near, along) = self.view.camera.ray(viewport, [cursor?.x, cursor?.y])?;
        let normal = mode.frame.rotation.rotate(Vec3::Z);
        let world = ray_plane(near, along, mode.frame.translation, normal)?;
        let local = mode.frame.matrix().inverse()?.transform_point(world);
        let pixel = self.view.camera.world_per_pixel(viewport.extent.height, world);
        Some(([local.x, local.y], pixel * SNAP_REACH * self.ui.scale_factor as f64))
    }

    /// The pointer over the viewport while sketching: snapping, the tool's
    /// curve to the cursor, or the dragged point.
    pub(super) fn sketch_hover(&mut self, cursor: Option<PhysicalPosition<f64>>) {
        let at = self.sketch_cursor(cursor);
        let Some(mode) = &mut self.sketching else { return };
        if mode.dragging() {
            let at = at.map(|(at, _)| at).filter(|&at| mode.drag_at() != Some(at));
            let Some(sketch) = at.and_then(|at| mode.drag_to(at)) else { return };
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
        if mode.hanging() {
            return self.drop_sketch_drag();
        }
        if mode.placing() {
            return self.finish_sketch_value();
        }
        if !toggle && mode.start_drag() {
            return;
        }
        let clicked = mode.click(toggle, Instant::now());
        self.redraw.mark(RedrawFlags::OVERLAY);
        match clicked {
            Clicked::Nothing => {}
            Clicked::Done(sketch) => self.commit_sketch(sketch),
            Clicked::Refused(refused) => self.notice = Some(refusal(mode.shown(), "constraint", &refused)),
            Clicked::Wrong(kind) => self.notice = Some(format!("{} takes {}", kind.name(), kind.takes())),
        }
    }

    /// The release that ends a drag commits where the point or label went;
    /// after a press that never moved, it is a click. A hanging end waits
    /// for a press instead.
    pub(super) fn sketch_release(&mut self) {
        let Some(mode) = &mut self.sketching else { return };
        if !mode.dragging() || mode.hanging() {
            return;
        }
        if !mode.drag_moved() {
            mode.end_drag(&self.doc);
            mode.click(false, Instant::now());
            self.redraw.mark(RedrawFlags::OVERLAY);
            return;
        }
        self.drop_sketch_drag();
    }

    /// Commits where the dragged point or label went, a point joined to
    /// what it snapped to.
    fn drop_sketch_drag(&mut self) {
        let at = self.sketch_cursor(Some(self.cursor));
        let Some(mode) = &mut self.sketching else { return };
        let previewed = !mode.drags_point() || self.doc.previewing();
        let moved = at.and_then(|(at, _)| mode.drag_to(at)).filter(|_| previewed);
        match moved {
            Some(moved) => {
                let (sketch, refused) = mode.dropped(moved);
                let notice = refused.map(|refused| match refused {
                    Refused::Invalid => "Not joined: a line or curve would collapse".to_string(),
                    refused => refusal(&sketch, "join", &refused),
                });
                let command = mode.command(&mut self.doc, sketch);
                self.commit(command);
                self.notice = notice;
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

    /// A drawing tool's button or key: starts it, or ends it when it runs.
    /// `None` is the select button, which ends any tool.
    pub(super) fn sketch_tool(&mut self, tool: Option<SketchTool>) {
        let Some(mode) = &mut self.sketching else { return };
        let tool = tool.map(Tool::Draw).filter(|&tool| mode.tool != Some(tool));
        if tool.is_some() || mode.tool.is_some() {
            mode.selected.clear();
        }
        mode.set_tool(tool);
        self.redraw.mark(RedrawFlags::OVERLAY);
    }

    /// A constraint's button: applies it to a selection that makes it, else
    /// runs its tool.
    pub(super) fn sketch_constraint_tool(&mut self, kind: ConstraintKind) {
        let Some(mode) = &mut self.sketching else { return };
        match mode.start_constraint(kind) {
            Some(Ok(sketch)) => self.commit_sketch(sketch),
            Some(Err(refused)) => self.notice = Some(refusal(mode.shown(), "constraint", &refused)),
            None => {}
        }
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
        let marks = sketch_marks(mode.shown(), mode.frame, &self.view.camera, viewport, scale);
        let pixel = iron_oxide::primitives::Vec2::new(cursor.x as f32, cursor.y as f32);
        marks.iter().find(|mark| mark.contains(pixel, scale)).map(|mark| (mark.constraint, mark.place()))
    }

    /// `D`: dimensions the selection as it measures, and starts typing the value.
    pub(super) fn sketch_dimension(&mut self) {
        let Some(mode) = &mut self.sketching else { return };
        match mode.dimensioned() {
            Some(Ok(())) => {}
            Some(Err(refused)) => self.notice = Some(refusal(mode.shown(), "dimension", &refused)),
            None => self.notice = Some("D dimensions a line, two points, a point and a line, two lines or a curve".into()),
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
    }

    /// `Shift+C`: the constraints the selection can take, in a pie at the cursor.
    pub(super) fn sketch_constrain_menu(&mut self) {
        let Some(mode) = &self.sketching else { return };
        let offered = mode.offered();
        if offered.is_empty() {
            self.notice = Some("No constraint fits the selection".into());
            return;
        }
        let entries = ui::constrain_menu(offered.iter().map(Constraint::name));
        self.sketch_offered = offered;
        self.open_pie(entries);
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
        if mode.editing().is_none() {
            return false;
        }
        if key.state != ElementState::Pressed {
            return !matches!(key.logical_key, Key::Named(NamedKey::Tab));
        }
        match &key.logical_key {
            Key::Named(NamedKey::Enter) => self.finish_sketch_value(),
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

    /// Enter, or a click while a dimension is placed: sets the value typed
    /// (`5`, `12/2 + 3mm`, `30°`), or places the dimension as it measures.
    fn finish_sketch_value(&mut self) {
        let Some(mode) = &mut self.sketching else { return };
        let Some((constraint, typed)) = mode.editing().map(|(c, t)| (c.clone(), t.unwrap_or_default().to_owned())) else { return };
        let angle = matches!(constraint, Constraint::Angle { .. });
        let units = if angle { ui::angle_units() } else { ui::length_units(&self.display) };
        let value = match (typed.is_empty(), parse_number(&typed, &units)) {
            (true, _) => None,
            (false, Some(shown)) if angle => Some(shown.to_radians()),
            (false, Some(shown)) => Some(self.display.unit.to_mm(shown)),
            (false, None) => {
                self.notice = Some(format!("{typed} is not a number"));
                return;
            }
        };
        match mode.finish_editing(value) {
            Some(Ok(sketch)) => self.commit_sketch(sketch),
            Some(Err(refused)) => self.notice = Some(refusal(mode.shown(), "value", &refused)),
            None => {}
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
    }

    pub(super) fn sketch_delete(&mut self) {
        let Some(mode) = &mut self.sketching else { return };
        if let Some(sketch) = mode.removing_selected() {
            self.commit_sketch(sketch);
        }
    }

    /// `Q`: the selected curves become construction, or all back.
    /// `V`: detaches the selected curve's end and hangs it on the cursor,
    /// previewed at once.
    pub(super) fn sketch_detach(&mut self) {
        let Some(mode) = &mut self.sketching else { return };
        match mode.start_detach() {
            Ok(()) => self.sketch_hover(Some(self.cursor)),
            Err(why) => self.notice = Some(why.to_string()),
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
    }

    pub(super) fn sketch_construction(&mut self) {
        let Some(mode) = &self.sketching else { return };
        match mode.toggling_construction() {
            Some(sketch) => self.commit_sketch(sketch),
            None => self.notice = Some("Q makes the selected lines, circles and arcs construction".into()),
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
pub(super) fn refusal(sketch: &Sketch, what: &str, refused: &Refused) -> String {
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

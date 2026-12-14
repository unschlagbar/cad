//! The revolve tool: regions of one sketch turned around a line of it by an
//! angle the pointer drags or a typed value, with an op on the body the
//! sketch lies on. Without a selected line it first asks for a click on
//! one. The feature is previewed in the document from a full turn until the
//! tool is confirmed (one step) or cancelled; the adjust panel shows its
//! values while it runs and changes them once it is committed.

use std::{f64::consts::TAU, fmt::Write};

use pyronyx::vk::Rect2D;
use winit::{dpi::PhysicalPosition, event_loop::ActiveEventLoop};

use super::{
    App,
    modal::{Modal, PointerGrab},
    properties::LastOp,
    redraw::RedrawFlags,
    sketching::SNAP_REACH,
    sweep::Sweep,
    tool_input::{Keys, ScreenTurn, Typed, VirtualCursor, angle_step, snap},
};
use crate::{
    doc::{Command, Document, Feature, FeatureId, FeatureKind, Revolve},
    kernel::region::RegionName,
    math::Vec3,
    render::{OrbitCamera, Renderer},
    sketch::{Entity, EntityId, Item},
};

/// Where the view looks along the axis closer than this, the cursor's turn
/// around it drags the angle: the cosine of 10°.
const ALONG_VIEW: f64 = 0.985;
/// The angle per logical pixel of motion across the axis, degrees.
const DEGREES_PER_PIXEL: f64 = 0.5;

/// A revolve's values, what its feature and its step are made of: the
/// running tool's, and the adjust panel's once it is committed.
#[derive(Clone, Debug)]
pub struct Revolution {
    pub sweep: Sweep,
    /// A line of the sketch.
    pub axis: EntityId,
    /// Radians, counter-clockwise seen from where the axis points; negative
    /// turns the other way, a full turn either way is the same solid.
    pub angle: f64,
}

impl Revolution {
    fn kind(&self) -> FeatureKind {
        let sweep = &self.sweep;
        FeatureKind::Revolve(Revolve {
            sketch: sweep.sketch,
            regions: sweep.regions.clone(),
            axis: self.axis,
            angle: self.angle,
            op: sweep.combine(),
        })
    }

    pub fn feature(&self) -> Feature {
        self.sweep.feature(self.kind())
    }

    /// What previews the current values.
    pub fn preview(&self, doc: &Document) -> Command {
        self.sweep.preview(doc, self.kind())
    }

    /// The step the values make.
    pub fn command(&self) -> Command {
        self.sweep.command(self.kind())
    }

    /// Why the document cannot evaluate the feature, if it cannot.
    pub fn error(&self, doc: &Document) -> Option<String> {
        let id = self.feature().id;
        (doc.errors().iter()).find(|(feature, _)| *feature == id).map(|(_, error)| format!("The revolve fails: {error}"))
    }
}

/// The axis to click, before the revolve starts.
pub struct AxisPick {
    pub sketch: FeatureId,
    regions: Vec<RegionName>,
    /// The line under the cursor, with its ends in the world.
    pub hovered: Option<(EntityId, [Vec3; 2])>,
}

/// How the pointer becomes an angle, decided when the tool starts.
#[derive(Clone, Copy, Debug)]
enum Reading {
    /// Motion along this unit direction on screen, across the axis.
    Across([f64; 2]),
    /// The view looks along the axis: the cursor's turn around it on screen,
    /// counted the other way where the axis points at the viewer.
    Turn { toward_viewer: bool },
}

pub struct RevolveTool {
    pub values: Revolution,
    /// On the axis, nearest the regions' middle.
    pub pivot: Vec3,
    /// The axis's direction in the world.
    pub direction: Vec3,
    reading: Reading,
    /// The UI scale factor: motion is read in logical pixels.
    scale: f64,
    pub pointer: VirtualCursor,
    turn: ScreenTurn,
    pub typed: Typed,
    /// Why the last preview could not be evaluated.
    pub error: Option<String>,
}

impl RevolveTool {
    /// The tool on `regions` of sketch `sketch` around its line `axis`
    /// (`Sweep::new`), `None` when the sketch is not evaluated or `axis` is
    /// no line of it. `cursor` is in physical pixels, `scale` the UI scale
    /// factor.
    pub fn new(
        doc: &mut Document,
        sketch: FeatureId,
        regions: Vec<RegionName>,
        axis: EntityId,
        camera: &OrbitCamera,
        viewport: Rect2D,
        cursor: [f64; 2],
        scale: f32,
    ) -> Option<Self> {
        let frame = doc.frame(sketch)?;
        let [a, b] = line_ends(doc, sketch, axis)?;
        let sweep = Sweep::new(doc, sketch, regions)?;
        let middle = sweep.middle(doc)?;
        let along = [b[0] - a[0], b[1] - a[1]];
        let t = ((middle[0] - a[0]) * along[0] + (middle[1] - a[1]) * along[1]) / (along[0] * along[0] + along[1] * along[1]);
        let pivot = frame.matrix().transform_point(Vec3::new(a[0] + along[0] * t, a[1] + along[1] * t, 0.0));
        let direction = frame.rotation.rotate(Vec3::new(along[0], along[1], 0.0).normalize());
        let pivot_screen = camera.project(viewport, pivot);
        let unit = camera.world_per_pixel(viewport.extent.height, pivot) * 100.0;
        let across = match (pivot_screen, camera.project(viewport, pivot + direction * unit)) {
            (Some(p), Some(q)) if camera.forward().dot(direction).abs() < ALONG_VIEW => {
                let (x, y) = ((q.x - p.x) as f64, (q.y - p.y) as f64);
                let length = x.hypot(y);
                (length > 0.0).then(|| [-y / length, x / length])
            }
            _ => None,
        };
        let reading = match across {
            Some(across) => Reading::Across(across),
            None => Reading::Turn { toward_viewer: camera.forward().dot(direction) < 0.0 },
        };
        let values = Revolution { sweep, axis, angle: TAU };
        Some(Self {
            values,
            pivot,
            direction,
            reading,
            scale: scale as f64,
            pointer: VirtualCursor::new(viewport, cursor),
            turn: ScreenTurn::new(pivot_screen.map(|p| [p.x as f64, p.y as f64])),
            typed: Typed::default(),
            error: None,
        })
    }

    /// Raw motion of `dx`, `dy` pixels.
    pub fn motion(&mut self, dx: f64, dy: f64, keys: Keys) {
        let before = self.pointer.now;
        self.pointer.motion(dx, dy, keys);
        self.turn.follow(before, self.pointer.now);
    }

    /// Computes the angle for the current input.
    pub fn update(&mut self, keys: Keys) {
        self.values.angle = match self.typed.value() {
            Some(degrees) => degrees.to_radians().clamp(-TAU, TAU),
            None => {
                let angle = from_drag(self.dragged());
                match keys.snap {
                    true => snap(angle, angle_step(keys.fine)),
                    false => angle,
                }
            }
        };
    }

    /// How far the pointer turned the angle back since the start, radians.
    fn dragged(&self) -> f64 {
        match self.reading {
            Reading::Across(across) => {
                let (start, now) = (self.pointer.start, self.pointer.now);
                let pixels = (now[0] - start[0]) * across[0] + (now[1] - start[1]) * across[1];
                (pixels / self.scale * DEGREES_PER_PIXEL).to_radians()
            }
            // `turned` is clockwise on screen: counter-clockwise seen from
            // where the axis points when it points away from the viewer.
            Reading::Turn { toward_viewer } => match toward_viewer {
                true => -self.turn.turned,
                false => self.turn.turned,
            },
        }
    }

    /// Whether a line runs from the pivot to the cursor: the turn reading.
    pub fn turns(&self) -> bool {
        matches!(self.reading, Reading::Turn { .. })
    }

    /// Writes the angle as typed or as it is.
    pub fn write_value(&self, out: &mut String, decimals: usize) {
        let _ = match self.typed.typing() {
            true => write!(out, "{}| °", self.typed.text()),
            false => write!(out, "{:.*} °", decimals, self.values.angle.to_degrees()),
        };
    }
}

/// The angle a drag of `dragged` radians gives, from a full turn: one way
/// turns its end back through 0 to a full turn the other way, the other
/// way does the same from the full turn the other way, which is the same
/// solid as the start.
pub fn from_drag(dragged: f64) -> f64 {
    let dragged = dragged.clamp(-2.0 * TAU, 2.0 * TAU);
    match dragged >= 0.0 {
        true => TAU - dragged,
        false => -TAU - dragged,
    }
}

/// The ends of line `line` of the evaluated sketch, in the sketch.
fn line_ends(doc: &Document, sketch: FeatureId, line: EntityId) -> Option<[[f64; 2]; 2]> {
    let sketch = doc.sketch(sketch)?;
    let &Entity::Line { start, end } = sketch.entity(line)? else { return None };
    Some([sketch.point(start)?, sketch.point(end)?])
}

impl App {
    /// `Shift+R`: starts the revolve on the regions to sweep, leaving
    /// sketch mode first, around the line selected with them, else after a
    /// click on one.
    pub(super) fn start_revolve(&mut self, event_loop: &ActiveEventLoop) {
        let Some((sketch, regions)) = self.sweep_regions() else {
            self.notice = Some("Revolve takes the regions of a sketch: select them".into());
            return;
        };
        let axis = (self.sketching.iter())
            .flat_map(|mode| mode.selected.iter())
            .find_map(|item| match item {
                Item::Entity(id) => line_ends(&self.doc, sketch, *id).map(|_| *id),
                _ => None,
            });
        if self.sketching.is_some() {
            self.leave_sketch();
        }
        if self.view.finish() {
            self.redraw.mark(RedrawFlags::CAMERA);
        }
        self.ui.clear_hover();
        self.hover_viewport(None);
        match axis {
            Some(axis) => self.begin_revolve(event_loop, sketch, regions, axis),
            None => {
                self.modal = Some(Modal::RevolveAxis(AxisPick { sketch, regions, hovered: None }));
                self.hover_axis();
            }
        }
    }

    /// Starts dragging the angle around `axis`.
    fn begin_revolve(&mut self, event_loop: &ActiveEventLoop, sketch: FeatureId, regions: Vec<RegionName>, axis: EntityId) {
        let Some(viewport) = self.renderer.as_ref().and_then(Renderer::viewport) else {
            return;
        };
        let cursor = [self.cursor.x, self.cursor.y];
        let camera = self.view.camera;
        let scale = self.ui.scale_factor;
        let Some(tool) = RevolveTool::new(&mut self.doc, sketch, regions, axis, &camera, viewport, cursor, scale) else {
            return;
        };
        let Some(window) = &self.window else { return };
        let grab = PointerGrab::start(window, event_loop, self.cursor);
        self.set_last_op(Some(LastOp::Revolve(tool.values.clone())));
        self.modal = Some(Modal::Revolve { tool: Box::new(tool), grab });
        self.update_revolve();
    }

    /// The cursor moved while the axis is picked.
    pub(super) fn pick_axis_moved(&mut self, position: PhysicalPosition<f64>) {
        self.cursor = position;
        self.hover_axis();
    }

    /// Finds the line of the sketch under the cursor while the axis is
    /// picked.
    fn hover_axis(&mut self) {
        let Some(Modal::RevolveAxis(pick)) = &self.modal else { return };
        let line = self.line_under(pick.sketch, [self.cursor.x, self.cursor.y]);
        let Some(Modal::RevolveAxis(pick)) = &mut self.modal else { return };
        if pick.hovered.map(|(id, _)| id) != line.map(|(id, _)| id) {
            pick.hovered = line;
            self.redraw.mark(RedrawFlags::OVERLAY);
        }
    }

    /// The line of `sketch` nearest `cursor` on screen within the snap
    /// reach, with its ends in the world.
    pub(super) fn line_under(&self, sketch: FeatureId, cursor: [f64; 2]) -> Option<(EntityId, [Vec3; 2])> {
        let viewport = self.renderer.as_ref().and_then(Renderer::viewport)?;
        let (frame, sketch) = (self.doc.frame(sketch)?, self.doc.sketch(sketch)?);
        let camera = &self.view.camera;
        let reach = SNAP_REACH * self.ui.scale_factor as f64;
        (sketch.entities())
            .filter_map(|(id, entity)| {
                let &Entity::Line { start, end } = entity else { return None };
                let ends = [sketch.point(start)?, sketch.point(end)?].map(|[x, y]| frame.matrix().transform_point(Vec3::new(x, y, 0.0)));
                let [a, b] = ends.map(|p| camera.project(viewport, p));
                let distance = segment_distance(cursor, a?, b?);
                (distance <= reach).then_some((id, ends, distance))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(id, ends, _)| (id, ends))
    }

    /// A left press while the axis is picked: the hovered line is the axis.
    pub(super) fn pick_axis_clicked(&mut self, event_loop: &ActiveEventLoop) {
        let Some(Modal::RevolveAxis(pick)) = &self.modal else { return };
        let Some((axis, _)) = pick.hovered else { return };
        let Some(Modal::RevolveAxis(pick)) = self.modal.take() else { return };
        self.redraw.mark(RedrawFlags::OVERLAY);
        self.begin_revolve(event_loop, pick.sketch, pick.regions, axis);
    }

    /// Raw motion during the revolve.
    pub(super) fn move_revolve(&mut self, dx: f64, dy: f64) {
        let keys = self.tool_keys();
        if let Some(Modal::Revolve { tool, .. }) = &mut self.modal {
            tool.motion(dx, dy, keys);
        }
        self.update_revolve();
    }

    /// Previews the running revolve for the current input.
    pub(super) fn update_revolve(&mut self) {
        let keys = self.tool_keys();
        let Some(Modal::Revolve { tool, .. }) = &mut self.modal else { return };
        tool.update(keys);
        let values = tool.values.clone();
        let before = self.doc.mark();
        self.doc.preview(values.preview(&self.doc));
        self.document_previewed(before);
        let error = values.error(&self.doc);
        if let Some(Modal::Revolve { tool, .. }) = &mut self.modal {
            tool.error = error;
        }
        self.show_last_op(LastOp::Revolve(values));
    }

    /// Ends the revolve: commits it as one step, whose values the adjust
    /// panel then changes, or with `cancel`, without an angle or when it
    /// fails takes the preview back.
    pub(super) fn end_revolve(&mut self, tool: &RevolveTool, cancel: bool) {
        let values = &tool.values;
        let refused = match (cancel, values.angle == 0.0) {
            (true, _) => None,
            (false, true) => Some("A revolve needs an angle".to_string()),
            (false, false) => values.error(&self.doc),
        };
        if cancel || refused.is_some() {
            self.notice = refused;
            self.set_last_op(None);
            let before = self.doc.mark();
            if self.doc.cancel() {
                self.document_previewed(before);
            }
            return;
        }
        if self.commit(values.command()) {
            self.set_last_op(Some(LastOp::Revolve(values.clone())));
        }
    }
}

/// The distance from `p` to the segment from `a` to `b`, all on screen.
fn segment_distance(p: [f64; 2], a: iron_oxide::primitives::Vec2<f32>, b: iron_oxide::primitives::Vec2<f32>) -> f64 {
    let (a, b) = ([a.x as f64, a.y as f64], [b.x as f64, b.y as f64]);
    let d = [b[0] - a[0], b[1] - a[1]];
    let length = d[0] * d[0] + d[1] * d[1];
    let t = match length > 0.0 {
        true => (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / length).clamp(0.0, 1.0),
        false => 0.0,
    };
    (p[0] - a[0] - d[0] * t).hypot(p[1] - a[1] - d[1] * t)
}

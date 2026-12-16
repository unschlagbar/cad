//! The extrude tool: regions of one sketch swept along its normal by a
//! distance the pointer drags or a typed value, with an op on the body the
//! sketch lies on. The feature is previewed in the document until the tool
//! is confirmed (one step) or cancelled. The adjust panel shows its values
//! while it runs and changes them once it is committed. On a cap of an
//! extrude that is there (`G`), the tool edits it: the cap follows the
//! pointer.

use std::fmt::Write;

use pyronyx::vk::Rect2D;
use winit::event_loop::ActiveEventLoop;

use super::{
    App,
    modal::{Modal, PointerGrab},
    properties::LastOp,
    redraw::RedrawFlags,
    sweep::{Sweep, SweepOp},
    tool_input::{AlongLine, Keys, Typed, VirtualCursor, snap},
};
use crate::{
    doc::{Combine, Command, Document, Extrude, FeatureId, FeatureKind},
    kernel::{region::RegionName, sweep::Origin},
    math::Vec3,
    render::{Display, OrbitCamera, Renderer, Unit},
};

/// An extrude's values, what its feature and its step are made of: the
/// running tool's, and the adjust panel's once it is committed.
#[derive(Clone, Debug)]
pub struct Extrusion {
    pub sweep: Sweep,
    /// The distance is the whole length, half to each side.
    pub symmetric: bool,
    /// Signed, millimetres: negative runs against the normal. Through its
    /// target, only its sign counts (zero runs against the normal), and it
    /// shows the length the evaluation came to (`Extrusion::follow`).
    pub distance: f64,
    /// It runs through its target (`Extrude::through`).
    pub through: bool,
}

impl Extrusion {
    fn kind(&self) -> FeatureKind {
        let d = self.distance;
        let (from, to) = match self.symmetric {
            true => (-d.abs() / 2.0, d.abs() / 2.0),
            false => (d.min(0.0), d.max(0.0)),
        };
        let sweep = &self.sweep;
        let (regions, op, through) = (sweep.regions.clone(), sweep.combine(), self.through);
        FeatureKind::Extrude(Extrude { sketch: sweep.sketch, regions, from, to, op, through })
    }

    /// Runs through the target, or by its distance again; through only with
    /// a body to take.
    pub fn set_through(&mut self, through: bool) -> Result<(), String> {
        if through && self.sweep.combine() == Combine::New {
            return Err("Through takes a body: join, cut or intersect one".into());
        }
        self.through = through;
        Ok(())
    }

    /// Takes `op` (`Sweep::set_op`); a new body runs through nothing, so
    /// through goes off. Returns whether it did.
    pub fn set_op(&mut self, op: SweepOp) -> bool {
        let fits = self.sweep.set_op(op);
        self.through_settled();
        fits
    }

    /// Takes the op of the panel's choice `index` (`Sweep::choose_op`).
    pub fn choose_op(&mut self, index: f64) -> Result<(), String> {
        self.sweep.choose_op(index)?;
        self.through_settled();
        Ok(())
    }

    fn through_settled(&mut self) {
        self.through &= self.sweep.combine() != Combine::New;
    }

    /// Through its target, the distance as far as the evaluation made it,
    /// its sign the way it runs.
    pub fn follow(&mut self, doc: &Document) {
        if let (true, Some((from, to))) = (self.through, doc.extent(self.sweep.id())) {
            self.distance = if self.symmetric { to - from } else if to > 0.0 { to } else { from };
        }
    }

    /// The values of extrude `id` of `doc`, for a tool that edits it, or
    /// why its extent is not one the tool keeps.
    fn of(doc: &Document, id: FeatureId) -> Result<Self, &'static str> {
        let Some(FeatureKind::Extrude(extrude)) = doc.feature(id).map(|f| &f.kind) else {
            return Err("It is not an extrude");
        };
        if extrude.through {
            return Err("It runs through its target: it has no cap to drag");
        }
        let (from, to) = (extrude.from, extrude.to);
        let (symmetric, distance) = match () {
            _ if from == -to => (true, to - from),
            _ if from == 0.0 => (false, to),
            _ if to == 0.0 => (false, from),
            _ => return Err("Its extent starts off its sketch"),
        };
        let sweep = Sweep::editing(doc, id, extrude.sketch, extrude.regions.clone(), extrude.op).ok_or("Its sketch is gone")?;
        Ok(Self { sweep, symmetric, distance, through: false })
    }

    /// Whether committing makes an extrude: one with a length, or through.
    pub fn makes_something(&self) -> bool {
        self.through || self.distance != 0.0
    }

    /// What previews the current values.
    pub fn preview(&self, doc: &Document) -> Command {
        self.sweep.preview(doc, self.kind())
    }

    /// The step the values make.
    pub fn command(&self) -> Command {
        self.sweep.command(self.kind())
    }
}

pub struct ExtrudeTool {
    pub values: Extrusion,
    /// On a body's face the op follows the drag until one is chosen: out of
    /// the body joins, into it cuts.
    op_follows: bool,
    /// The distance the pointer drags from, and how much it changes per
    /// millimetre of drag along the normal: on a cap, as far as the cap
    /// follows the pointer.
    from: f64,
    per_drag: f64,
    /// Along the sketch's normal, through the middle of the regions on the
    /// sketch's plane, or on the cap.
    pub line: AlongLine,
    pub pointer: VirtualCursor,
    pub typed: Typed,
}

impl ExtrudeTool {
    /// The tool on `regions` of sketch `sketch` (`Sweep::new`), `None` when
    /// the sketch is not evaluated; on a body's face the op follows the
    /// drag. `cursor` is in physical pixels.
    pub fn new(
        doc: &mut Document,
        sketch: FeatureId,
        regions: Vec<RegionName>,
        camera: OrbitCamera,
        viewport: Rect2D,
        cursor: [f64; 2],
    ) -> Option<Self> {
        let sweep = Sweep::new(doc, sketch, regions)?;
        let op_follows = sweep.on_face;
        let values = Extrusion { sweep, symmetric: false, distance: 0.0, through: false };
        Self::with(doc, values, op_follows, 0.0, 1.0, camera, viewport, cursor)
    }

    /// The tool on cap `cap` of extrude `feature` of `doc`, which follows
    /// the pointer, or why it cannot be dragged.
    pub fn pulling(
        doc: &Document,
        feature: FeatureId,
        cap: Origin,
        camera: OrbitCamera,
        viewport: Rect2D,
        cursor: [f64; 2],
    ) -> Result<Self, &'static str> {
        let values = Extrusion::of(doc, feature)?;
        let d = values.distance;
        let (height, per_drag) = match (values.symmetric, cap) {
            (true, Origin::End) => (d.abs() / 2.0, 2.0),
            (true, _) => (-d.abs() / 2.0, -2.0),
            (false, Origin::End) if d > 0.0 => (d, 1.0),
            (false, Origin::Start) if d < 0.0 => (d, 1.0),
            (false, _) => return Err("This cap lies on its sketch: drag its other cap"),
        };
        Self::with(doc, values, false, height, per_drag, camera, viewport, cursor).ok_or("Its sketch is gone")
    }

    /// The tool on `values`, its pivot `height` along the normal off the
    /// sketch's plane.
    #[allow(clippy::too_many_arguments)]
    fn with(
        doc: &Document,
        values: Extrusion,
        op_follows: bool,
        height: f64,
        per_drag: f64,
        camera: OrbitCamera,
        viewport: Rect2D,
        cursor: [f64; 2],
    ) -> Option<Self> {
        let frame = doc.frame(values.sweep.sketch)?;
        let [x, y] = values.sweep.middle(doc)?;
        let pivot = frame.matrix().transform_point(Vec3::new(x, y, height));
        let normal = frame.rotation.rotate(Vec3::Z);
        Some(Self {
            from: values.distance,
            values,
            op_follows,
            per_drag,
            line: AlongLine::new(pivot, normal, camera, viewport),
            pointer: VirtualCursor::new(viewport, cursor),
            typed: Typed::default(),
        })
    }

    /// Chooses `op`, which then no longer follows the drag; join, cut and
    /// intersect only with a body to take. Returns whether it did.
    pub fn set_op(&mut self, op: SweepOp) -> bool {
        let fits = self.values.set_op(op);
        self.op_follows &= !fits;
        fits
    }

    /// Computes the distance for the current input, and the op where it
    /// follows the drag. `scale` is the UI scale factor.
    pub fn update(&mut self, keys: Keys, unit: Unit, scale: f32) {
        let distance = match self.typed.value() {
            Some(typed) => unit.to_mm(typed),
            None => {
                let dragged = self.from + self.per_drag * self.line.dragged(&self.pointer);
                match keys.snap {
                    true => snap(dragged, self.line.step(unit, scale, keys.fine)),
                    false => dragged,
                }
            }
        };
        let values = &mut self.values;
        values.distance = distance;
        if self.op_follows {
            let into = values.distance < 0.0 && !values.symmetric;
            values.sweep.op = if into { SweepOp::Cut } else { SweepOp::Join };
        }
    }

    /// Writes the distance as typed or as it is.
    pub fn write_value(&self, out: &mut String, display: &Display) {
        let symbol = display.unit.symbol();
        let _ = match self.typed.typing() {
            true => write!(out, "{}| {symbol}", self.typed.text()),
            false => write!(out, "{:.*} {symbol}", display.decimals, display.unit.length(self.values.distance)),
        };
    }
}

impl App {
    /// `E`: starts the extrude on the regions to extrude, leaving sketch
    /// mode first.
    pub(super) fn start_extrude(&mut self, event_loop: &ActiveEventLoop) {
        let Some((sketch, regions)) = self.sweep_regions() else {
            self.notice = Some("Extrude takes the regions of a sketch: select them".into());
            return;
        };
        if self.sketching.is_some() {
            self.leave_sketch();
        }
        if self.view.finish() {
            self.redraw.mark(RedrawFlags::CAMERA);
        }
        let Some(viewport) = self.renderer.as_ref().and_then(Renderer::viewport) else {
            return;
        };
        let cursor = [self.cursor.x, self.cursor.y];
        let Some(tool) = ExtrudeTool::new(&mut self.doc, sketch, regions, self.view.camera, viewport, cursor) else {
            return;
        };
        self.run_extrude(event_loop, tool);
    }

    pub(super) fn run_extrude(&mut self, event_loop: &ActiveEventLoop, tool: ExtrudeTool) {
        self.ui.clear_hover();
        self.hover_viewport(None);
        let Some(window) = &self.window else { return };
        let grab = PointerGrab::start(window, event_loop, self.cursor);
        self.set_last_op(Some(LastOp::Extrude(tool.values.clone())));
        self.modal = Some(Modal::Extrude { tool: Box::new(tool), grab });
        self.update_extrude();
    }

    /// `T` during the extrude: through its target, or by its distance again.
    pub(super) fn toggle_through(&mut self) {
        let Some(Modal::Extrude { tool, .. }) = &mut self.modal else { return };
        let through = !tool.values.through;
        if let Err(why) = tool.values.set_through(through) {
            self.notice = Some(why);
            return;
        }
        self.update_extrude();
    }

    /// `S` during the extrude.
    pub(super) fn toggle_symmetric(&mut self) {
        let Some(Modal::Extrude { tool, .. }) = &mut self.modal else { return };
        tool.values.symmetric = !tool.values.symmetric;
        self.update_extrude();
    }

    /// Raw motion during the extrude.
    pub(super) fn move_extrude(&mut self, dx: f64, dy: f64) {
        let keys = self.tool_keys();
        if let Some(Modal::Extrude { tool, .. }) = &mut self.modal {
            tool.pointer.motion(dx, dy, keys);
        }
        self.update_extrude();
    }

    /// Previews the running extrude for the current input.
    pub(super) fn update_extrude(&mut self) {
        let keys = self.tool_keys();
        let Some(Modal::Extrude { tool, .. }) = &mut self.modal else { return };
        tool.update(keys, self.display.unit, self.ui.scale_factor);
        let values = tool.values.clone();
        let before = self.doc.mark();
        self.doc.preview(values.preview(&self.doc));
        self.document_previewed(before);
        self.show_last_op(LastOp::Extrude(values));
    }

    /// Ends the extrude: commits it as one step, whose values the adjust
    /// panel then changes, or with `cancel` or without a length takes the
    /// preview back.
    pub(super) fn end_extrude(&mut self, tool: &ExtrudeTool, cancel: bool) {
        let values = &tool.values;
        if cancel || !values.makes_something() {
            if !cancel {
                self.notice = Some("An extrude needs a length".into());
            }
            self.set_last_op(None);
            let before = self.doc.mark();
            if self.doc.cancel() {
                self.document_previewed(before);
            }
            return;
        }
        if self.commit(values.command()) {
            self.set_last_op(Some(LastOp::Extrude(values.clone())));
        }
    }
}

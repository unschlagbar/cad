//! The extrude tool: regions of one sketch swept along its normal by a
//! distance the pointer drags or a typed value, with an op on the body the
//! sketch lies on. The feature is previewed in the document until the tool
//! is confirmed (one step) or cancelled.

use std::fmt::Write;

use pyronyx::vk::Rect2D;
use winit::event_loop::ActiveEventLoop;

use super::{
    App,
    modal::{Modal, PointerGrab},
    redraw::RedrawFlags,
    tool_input::{Keys, Typed, VirtualCursor, length_step, snap},
};
use crate::{
    doc::{BodyId, Combine, Command, Document, Extrude, Feature, FeatureId, FeatureKind, Op, Selected, SketchFeature, SketchPlane},
    kernel::region::RegionName,
    math::{Vec3, ray_plane},
    render::{Display, OrbitCamera, Renderer, Unit},
    sketch::Item,
};

/// Where the view looks along the normal closer than this, the pointer's
/// vertical motion drags the distance: the sine of 10°.
const ALONG_VIEW: f64 = 0.17;

/// What the extruded solid does with the body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtrudeOp {
    New,
    Join,
    Cut,
    Intersect,
}

impl ExtrudeOp {
    pub fn name(self) -> &'static str {
        match self {
            Self::New => "New body",
            Self::Join => "Join",
            Self::Cut => "Cut",
            Self::Intersect => "Intersect",
        }
    }

    fn op(self) -> Option<Op> {
        match self {
            Self::New => None,
            Self::Join => Some(Op::Union),
            Self::Cut => Some(Op::Difference),
            Self::Intersect => Some(Op::Intersection),
        }
    }
}

/// How the pointer becomes a distance, decided when the tool starts.
#[derive(Clone, Copy, Debug)]
enum Reading {
    /// Where the ray meets the plane through the normal with this normal,
    /// the one that faces the view most.
    Plane(Vec3),
    /// The view looks along the normal: millimetres per pixel of upward
    /// motion, negative where the normal points away from the viewer.
    Vertical(f64),
}

pub struct ExtrudeTool {
    id: FeatureId,
    sketch: FeatureId,
    regions: Vec<RegionName>,
    /// Where the feature goes in the list.
    at: usize,
    /// The body join, cut and intersect take, if any.
    target: Option<BodyId>,
    pub op: ExtrudeOp,
    /// The distance is the whole length, half to each side.
    pub symmetric: bool,
    /// Signed, millimetres: negative runs against the normal.
    pub distance: f64,
    /// On the sketch's plane, in the middle of the regions.
    pub pivot: Vec3,
    pub normal: Vec3,
    camera: OrbitCamera,
    viewport: Rect2D,
    reading: Reading,
    pub pointer: VirtualCursor,
    pub typed: Typed,
}

impl ExtrudeTool {
    /// The tool on `regions` of sketch `sketch`, `None` when the sketch is
    /// not evaluated. Its feature gets a fresh id of `doc`; join is the op
    /// where the sketch lies on a body's face. `cursor` is in physical pixels.
    pub fn new(
        doc: &mut Document,
        sketch: FeatureId,
        regions: Vec<RegionName>,
        camera: OrbitCamera,
        viewport: Rect2D,
        cursor: [f64; 2],
    ) -> Option<Self> {
        let frame = doc.frame(sketch)?;
        let on_face = match &doc.feature(sketch)?.kind {
            FeatureKind::Sketch(SketchFeature { plane: SketchPlane::OnFace { face, .. }, .. }) => doc.face_body(face),
            _ => None,
        };
        let only = match doc.tops().map(|body| body.id).collect::<Vec<_>>()[..] {
            [only] => Some(only),
            _ => None,
        };
        let points = (doc.regions(sketch).iter())
            .filter(|region| regions.contains(&region.name))
            .flat_map(|region| region.filled.points.iter());
        let (mut low, mut high) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for p in points {
            low = [low[0].min(p[0]), low[1].min(p[1])];
            high = [high[0].max(p[0]), high[1].max(p[1])];
        }
        if low[0] > high[0] {
            return None;
        }
        let middle = Vec3::new((low[0] + high[0]) / 2.0, (low[1] + high[1]) / 2.0, 0.0);
        let pivot = frame.matrix().transform_point(middle);
        let normal = frame.rotation.rotate(Vec3::Z);
        let forward = camera.forward();
        let side = forward - normal * forward.dot(normal);
        let reading = match side.length() < ALONG_VIEW {
            true => {
                let per_pixel = camera.world_per_pixel(viewport.extent.height, pivot);
                Reading::Vertical(if normal.dot(forward) < 0.0 { per_pixel } else { -per_pixel })
            }
            false => Reading::Plane(side),
        };
        Some(Self {
            id: doc.new_feature_id(),
            sketch,
            regions,
            at: doc.rollback(),
            target: on_face.or(only),
            op: if on_face.is_some() { ExtrudeOp::Join } else { ExtrudeOp::New },
            symmetric: false,
            distance: 0.0,
            pivot,
            normal,
            camera,
            viewport,
            reading,
            pointer: VirtualCursor::new(viewport, cursor),
            typed: Typed::default(),
        })
    }

    /// Takes `op`; join, cut and intersect only with a body to take. Returns
    /// whether it did.
    pub fn set_op(&mut self, op: ExtrudeOp) -> bool {
        let fits = op == ExtrudeOp::New || self.target.is_some();
        if fits {
            self.op = op;
        }
        fits
    }

    /// Computes the distance for the current input. `scale` is the UI scale
    /// factor.
    pub fn update(&mut self, keys: Keys, unit: Unit, scale: f32) {
        self.distance = match self.typed.value() {
            Some(typed) => unit.to_mm(typed),
            None => {
                let dragged = self.dragged();
                match keys.snap {
                    true => snap(dragged, length_step(&self.camera, self.viewport, self.pivot, unit, scale, keys.fine)),
                    false => dragged,
                }
            }
        };
    }

    /// The distance the pointer dragged since the start, along the normal.
    fn dragged(&self) -> f64 {
        match self.reading {
            Reading::Plane(facing) => {
                let on_plane = |pixel| {
                    let (origin, direction) = self.camera.ray(self.viewport, pixel)?;
                    ray_plane(origin, direction, self.pivot, facing)
                };
                match (on_plane(self.pointer.start), on_plane(self.pointer.now)) {
                    (Some(from), Some(to)) => (to - from).dot(self.normal),
                    _ => 0.0,
                }
            }
            Reading::Vertical(per_pixel) => (self.pointer.start[1] - self.pointer.now[1]) * per_pixel,
        }
    }

    /// The feature for the current values.
    pub fn feature(&self) -> Feature {
        let d = self.distance;
        let (from, to) = match self.symmetric {
            true => (-d.abs() / 2.0, d.abs() / 2.0),
            false => (d.min(0.0), d.max(0.0)),
        };
        let op = match (self.op.op(), self.target) {
            (Some(op), Some(target)) => Combine::With(op, target),
            _ => Combine::New,
        };
        let extrude = Extrude { sketch: self.sketch, regions: self.regions.clone(), from, to, op };
        Feature { id: self.id, kind: FeatureKind::Extrude(extrude) }
    }

    /// What previews the current values: the feature's add the first time,
    /// then its change.
    pub fn preview(&self, doc: &Document) -> Command {
        match doc.feature(self.id) {
            Some(_) => Command::SetFeatures(vec![self.feature()]),
            None => self.command(),
        }
    }

    /// The step the tool commits: the feature's add, which takes the
    /// document from before the first preview to the current values.
    pub fn command(&self) -> Command {
        Command::AddFeatures(vec![(self.at, self.feature())])
    }

    /// Writes the distance as typed or as it is.
    pub fn write_value(&self, out: &mut String, display: &Display) {
        let symbol = display.unit.symbol();
        let _ = match self.typed.typing() {
            true => write!(out, "{}| {symbol}", self.typed.text()),
            false => write!(out, "{:.*} {symbol}", display.decimals, display.unit.length(self.distance)),
        };
    }
}

impl App {
    /// `E`: starts the extrude on the regions to extrude, leaving sketch
    /// mode first.
    pub(super) fn start_extrude(&mut self, event_loop: &ActiveEventLoop) {
        let Some((sketch, regions)) = self.extrude_regions() else {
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
        self.ui.clear_hover();
        self.hover_viewport(None);
        let Some(window) = &self.window else { return };
        let grab = PointerGrab::start(window, event_loop, self.cursor);
        self.modal = Some(Modal::Extrude { tool: Box::new(tool), grab });
        self.update_extrude();
    }

    /// Whether `E` finds regions to extrude, without gathering them.
    pub(super) fn can_extrude(&self) -> bool {
        let Some(sketch) = self.extrude_sketch() else { return false };
        let selected = match &self.sketching {
            Some(mode) => mode.selected.iter().any(|item| matches!(item, Item::Region(_))),
            None => true,
        };
        selected || self.doc.regions(sketch).len() == 1
    }

    /// The sketch `E` extrudes: the edited one, else the one of the region
    /// selected last.
    fn extrude_sketch(&self) -> Option<FeatureId> {
        match &self.sketching {
            Some(mode) => mode.feature,
            None => (self.selection.items().iter().rev()).find_map(|item| match item {
                Selected::Region(sketch, _) => Some(*sketch),
                _ => None,
            }),
        }
    }

    /// The regions `E` extrudes, with their sketch: the selected ones (in
    /// sketch mode, else those of the sketch of the one selected last), else
    /// the sketch's only region.
    fn extrude_regions(&self) -> Option<(FeatureId, Vec<RegionName>)> {
        let sketch = self.extrude_sketch()?;
        let mut regions: Vec<RegionName> = match &self.sketching {
            Some(mode) => (mode.selected.iter())
                .filter_map(|item| match item {
                    Item::Region(name) => Some(name.clone()),
                    _ => None,
                })
                .collect(),
            None => (self.selection.items().iter())
                .filter_map(|item| match item {
                    Selected::Region(of, name) if *of == sketch => Some(name.clone()),
                    _ => None,
                })
                .collect(),
        };
        if regions.is_empty()
            && let [only] = self.doc.regions(sketch)
        {
            regions.push(only.name.clone());
        }
        (!regions.is_empty()).then_some((sketch, regions))
    }

    /// An op key during the extrude.
    pub(super) fn extrude_op(&mut self, op: ExtrudeOp) {
        let Some(Modal::Extrude { tool, .. }) = &mut self.modal else { return };
        if !tool.set_op(op) {
            self.notice = Some(format!("{} needs a body: sketch on its face", op.name()));
            return;
        }
        self.update_extrude();
    }

    /// `S` during the extrude.
    pub(super) fn toggle_symmetric(&mut self) {
        let Some(Modal::Extrude { tool, .. }) = &mut self.modal else { return };
        tool.symmetric = !tool.symmetric;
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
        let command = tool.preview(&self.doc);
        let before = self.doc.mark();
        self.doc.preview(command);
        self.document_previewed(before);
    }

    /// Ends the extrude: commits it as one step, or with `cancel` or
    /// without a length takes the preview back.
    pub(super) fn end_extrude(&mut self, tool: &ExtrudeTool, cancel: bool) {
        if cancel || tool.distance == 0.0 {
            if !cancel {
                self.notice = Some("An extrude needs a length".into());
            }
            let before = self.doc.mark();
            if self.doc.cancel() {
                self.document_previewed(before);
            }
            return;
        }
        self.commit(tool.command());
    }
}

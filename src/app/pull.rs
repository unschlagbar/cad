//! Push and pull: `G` on a face of an extrude. On a cap the extrude tool
//! edits the extrude (`ExtrudeTool::pulling`); on a side, this tool drags the
//! sketch dimension that places the curve the side is swept from
//! (`Sketch::placing`), so the face follows the pointer along its outward
//! normal. The sketch is previewed in the document until the tool is
//! confirmed (one step) or cancelled.

use std::fmt::Write;

use pyronyx::vk::Rect2D;
use winit::event_loop::ActiveEventLoop;

use super::{
    App,
    modal::{Modal, PointerGrab},
    redraw::RedrawFlags,
    sketching::refusal,
    tool_input::{AlongLine, Keys, Typed, VirtualCursor, snap},
};
use crate::{
    doc::{BodyId, Command, Document, FaceKey, Feature, FeatureId, FeatureKind, Selected, SketchFeature},
    kernel::{Element, Surface, sweep::Origin},
    math::Vec3,
    render::{Display, OrbitCamera, Renderer, Unit},
    sketch::{ConstraintId, Entity, EntityId, Placing, Sketch},
};

pub struct PullTool {
    /// The sketch feature, with the evaluated sketch the drag starts from.
    sketch: FeatureId,
    base: SketchFeature,
    placing: Placing,
    /// The name of the dimension.
    pub name: &'static str,
    /// The value the sketch took last, and the sketch with it.
    pub value: f64,
    shown: Sketch,
    /// Why the sketch did not take the value asked for last.
    pub error: Option<String>,
    /// Along the face's outward normal, through the curve's middle halfway
    /// along the extrude.
    pub line: AlongLine,
    pub pointer: VirtualCursor,
    pub typed: Typed,
}

impl PullTool {
    /// The tool on face `face` of top body `body`, a side of an extrude, or
    /// why it cannot be pulled.
    pub fn new(
        doc: &Document,
        body: BodyId,
        face: u32,
        camera: OrbitCamera,
        viewport: Rect2D,
        cursor: [f64; 2],
    ) -> Result<Self, &'static str> {
        let named = doc.face_ref(body, face).ok_or("The face is gone")?;
        let FaceKey::Swept(Origin::Side(curve)) = named.face else {
            return Err("Not a side of an extrude");
        };
        let curve = EntityId(curve);
        let extrude = match doc.feature(named.feature).map(|f| &f.kind) {
            Some(FeatureKind::Extrude(extrude)) => extrude,
            _ => return Err("Not a side of an extrude"),
        };
        let sketch_id = extrude.sketch;
        let (Some(FeatureKind::Sketch(feature)), Some(sketch), Some(frame), Some((from, to))) = (
            doc.feature(sketch_id).map(|f| &f.kind),
            doc.sketch(sketch_id),
            doc.frame(sketch_id),
            doc.extent(named.feature),
        ) else {
            return Err("Its sketch is gone");
        };
        let (at, outward) = side_of(doc, body, face, sketch, curve).ok_or("Its curve is gone")?;
        let placing = sketch.placing(curve, at, outward).ok_or("No dimension places its curve: dimension it in its sketch")?;
        let constraint = sketch.constraint(placing.constraint).expect("a dimension of the sketch");
        let pivot = frame.matrix().transform_point(Vec3::new(at[0], at[1], (from + to) / 2.0));
        let direction = frame.rotation.rotate(Vec3::new(outward[0], outward[1], 0.0));
        let mut base = feature.clone();
        base.sketch = sketch.clone();
        Ok(Self {
            sketch: sketch_id,
            name: constraint.name(),
            value: placing.value,
            shown: base.sketch.clone(),
            base,
            placing,
            error: None,
            line: AlongLine::new(pivot, direction, camera, viewport),
            pointer: VirtualCursor::new(viewport, cursor),
            typed: Typed::default(),
        })
    }

    /// The dimension it drags.
    pub fn constraint(&self) -> ConstraintId {
        self.placing.constraint
    }

    /// Sets the value for the current input: typed, or as far as makes the
    /// face follow the pointer. A value the sketch refuses keeps the last.
    pub fn update(&mut self, keys: Keys, unit: Unit, scale: f32) {
        let value = match self.typed.value() {
            Some(typed) => unit.to_mm(typed),
            None => {
                let dragged = self.placing.value + self.line.dragged(&self.pointer) / self.placing.per_value;
                match keys.snap {
                    true => snap(dragged, self.line.step(unit, scale, keys.fine)),
                    false => dragged,
                }
            }
        };
        let mut sketch = self.base.sketch.clone();
        match sketch.set_value(self.placing.constraint, value) {
            Ok(()) => {
                (self.value, self.shown, self.error) = (value, sketch, None);
            }
            Err(refused) => self.error = Some(refusal(&self.base.sketch, "value", &refused)),
        }
    }

    /// The step, and what previews it: the sketch feature with the value.
    pub fn command(&self) -> Command {
        let kind = FeatureKind::Sketch(SketchFeature { sketch: self.shown.clone(), ..self.base.clone() });
        Command::SetFeatures(vec![Feature { id: self.sketch, kind }])
    }

    /// Writes the value as typed or as it is.
    pub fn write_value(&self, out: &mut String, display: &Display) {
        let symbol = display.unit.symbol();
        let _ = match self.typed.typing() {
            true => write!(out, "{}| {symbol}", self.typed.text()),
            false => write!(out, "{:.*} {symbol}", display.decimals, display.unit.length(self.value)),
        };
    }
}

/// A point of `curve` in its sketch and the outward normal there of face
/// `face` of `body`, swept from it, in the sketch's axes.
fn side_of(doc: &Document, body: BodyId, face: u32, sketch: &Sketch, curve: EntityId) -> Option<([f64; 2], [f64; 2])> {
    let (solid, index) = doc.face_source(body, face)?;
    let mesh = doc.solid(solid)?.source.mesh(doc.tolerance());
    let found = mesh.faces.get(index as usize)?;
    let way = if found.reversed != doc.subtracted(body, solid) { -1.0 } else { 1.0 };
    let unit = |v: [f64; 2]| {
        let length = v[0].hypot(v[1]);
        [way * v[0] / length, way * v[1] / length]
    };
    match (sketch.entity(curve)?.clone(), found.surface) {
        (Entity::Line { start, end }, Surface::Plane { normal, .. }) => {
            let (a, b) = (sketch.point(start)?, sketch.point(end)?);
            Some(([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0], unit([normal.x, normal.y])))
        }
        (Entity::Circle { center, radius }, _) => {
            let c = sketch.point(center)?;
            Some(([c[0] + radius, c[1]], unit([1.0, 0.0])))
        }
        (Entity::Arc { center, start, end }, _) => {
            let (c, s, e) = (sketch.point(center)?, sketch.point(start)?, sketch.point(end)?);
            let angle = |p: [f64; 2]| (p[1] - c[1]).atan2(p[0] - c[0]);
            let middle = angle(s) + (angle(e) - angle(s)).rem_euclid(std::f64::consts::TAU) / 2.0;
            let r = sketch.radius(curve)?;
            let radial = [middle.cos(), middle.sin()];
            Some(([c[0] + r * radial[0], c[1] + r * radial[1]], unit(radial)))
        }
        _ => None,
    }
}

impl App {
    /// The face of an extrude that is the whole selection: its body and
    /// index, the extrude and where on it the face comes from.
    pub(super) fn selected_extrude_face(&self) -> Option<(BodyId, u32, FeatureId, Origin)> {
        let [Selected::Element(body, Element::Face(face))] = self.selection.items() else {
            return None;
        };
        let named = self.doc.face_ref(*body, *face)?;
        let FaceKey::Swept(origin) = named.face else {
            return None;
        };
        matches!(self.doc.feature(named.feature)?.kind, FeatureKind::Extrude(_)).then_some((*body, *face, named.feature, origin))
    }

    /// `G` on a face of an extrude: a cap drags the extrude, a side the
    /// dimension that places its curve; else the status line says why not.
    pub(super) fn start_pull(&mut self, event_loop: &ActiveEventLoop, body: BodyId, face: u32, extrude: FeatureId, origin: Origin) {
        if self.view.finish() {
            self.redraw.mark(RedrawFlags::CAMERA);
        }
        let Some(viewport) = self.renderer.as_ref().and_then(Renderer::viewport) else {
            return;
        };
        let (camera, cursor) = (self.view.camera, [self.cursor.x, self.cursor.y]);
        let started = match origin {
            Origin::Start | Origin::End => {
                super::extrude::ExtrudeTool::pulling(&self.doc, extrude, origin, camera, viewport, cursor).map(|tool| self.run_extrude(event_loop, tool))
            }
            Origin::Side(_) => PullTool::new(&self.doc, body, face, camera, viewport, cursor).map(|tool| self.run_pull(event_loop, tool)),
        };
        if let Err(why) = started {
            self.notice = Some(why.into());
        }
    }

    fn run_pull(&mut self, event_loop: &ActiveEventLoop, tool: PullTool) {
        self.ui.clear_hover();
        self.hover_viewport(None);
        let Some(window) = &self.window else { return };
        let grab = PointerGrab::start(window, event_loop, self.cursor);
        self.set_last_op(None);
        self.modal = Some(Modal::Pull { tool: Box::new(tool), grab });
        self.update_pull();
    }

    /// Raw motion during the pull.
    pub(super) fn move_pull(&mut self, dx: f64, dy: f64) {
        let keys = self.tool_keys();
        if let Some(Modal::Pull { tool, .. }) = &mut self.modal {
            tool.pointer.motion(dx, dy, keys);
        }
        self.update_pull();
    }

    /// Previews the running pull for the current input.
    pub(super) fn update_pull(&mut self) {
        let keys = self.tool_keys();
        let Some(Modal::Pull { tool, .. }) = &mut self.modal else { return };
        tool.update(keys, self.display.unit, self.ui.scale_factor);
        let command = tool.command();
        let before = self.doc.mark();
        self.doc.preview(command);
        self.document_previewed(before);
    }

    /// Ends the pull: commits it as one step, or with `cancel` takes the
    /// preview back.
    pub(super) fn end_pull(&mut self, tool: &PullTool, cancel: bool) {
        if cancel {
            let before = self.doc.mark();
            if self.doc.cancel() {
                self.document_previewed(before);
            }
            return;
        }
        self.commit(tool.command());
    }
}

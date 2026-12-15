//! What lies under the pointer in the viewport: the gizmo first, then the
//! model, which the renderer's pick answers later (`apply_pick`), and the
//! sheets (sketch regions and origin planes) in front of it.

use pyronyx::vk::Rect2D;
use winit::dpi::PhysicalPosition;

use super::{App, redraw::RedrawFlags, selecting::Click, waiting::Waiting};
use crate::{
    doc::{PickMode, PlaneHit, RayHit, Selected},
    render::{Hit, Lost, Renderer, VIEWPORT_CANVAS},
};

/// How near its outline an origin plane takes the pointer, in logical
/// pixels, where a region or a body lies under the pointer too.
const PLANE_RIM: f64 = 10.0;

/// The viewport's hover, as the image on screen shows it.
#[derive(Default)]
pub(super) struct Hover {
    /// The element under the cursor.
    pub hit: Option<Hit>,
    /// The sheet under the cursor, in front of `hit`.
    pub sheet: Option<Selected>,
    /// A frame changed the scene under the cursor since the last pick.
    pub stale: bool,
    /// A pick was asked for and its answer is wanted.
    pub picking: bool,
    /// A click on the viewport that waits for the pick under it.
    pub pending_click: Option<Click>,
}

impl App {
    /// Hover tests the viewport at `cursor`, `None` when it is not over it:
    /// the gizmo first, then the model under it, whose answer comes later
    /// (`apply_pick`). Sketch mode hovers its own items. The view widget
    /// takes the pointer from all of them.
    pub(super) fn hover_viewport(&mut self, cursor: Option<PhysicalPosition<f64>>) {
        let cursor = cursor.filter(|&c| self.navigator_at(c).is_none());
        if self.sketching.is_some() {
            return self.sketch_hover(cursor);
        }
        if let Some(Waiting::Axis { .. }) = self.waiting {
            self.clear_hover();
            return self.hover_waiting_axis(cursor.map(|c| [c.x, c.y]));
        }
        let mode = self.pick_mode();
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        if renderer.hover_gizmo(cursor.filter(|_| self.display.gizmo)) {
            self.redraw.mark(RedrawFlags::OVERLAY);
        }
        match cursor {
            Some(cursor) if renderer.gizmo_hovered().is_none() => {
                if renderer.request_pick(cursor, self.ui.scale_factor, mode).is_err() {
                    return self.renderer_lost(RedrawFlags::empty());
                }
                self.hover.picking = true;
            }
            _ => self.clear_hover(),
        }
    }

    /// Hover tests the viewport again at the cursor, after the scene moved under it.
    pub(super) fn refresh_hover(&mut self) {
        self.hover.stale = false;
        let over_viewport = self.ui.hovered_canvas() == Some(VIEWPORT_CANVAS);
        self.hover_viewport(over_viewport.then_some(self.cursor));
    }

    /// Nothing is hovered, and no pick or click waits.
    pub(super) fn clear_hover(&mut self) {
        self.hover.picking = false;
        self.hover.pending_click = None;
        self.set_hover(None, None);
    }

    /// Takes the answer of the last pick, if it came, and runs the click
    /// that waited for it.
    pub(super) fn apply_pick(&mut self) {
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        let answer = match renderer.take_pick() {
            Ok(answer) => answer,
            Err(Lost) => return self.renderer_lost(RedrawFlags::empty()),
        };
        if let Some(hit) = answer
            && std::mem::take(&mut self.hover.picking)
        {
            // The pick saw the last frame; the body can be gone since.
            let shown = |hit: &Hit| self.doc.body(hit.body).is_some() && self.doc.top(hit.body) == hit.body;
            let hit = hit.filter(shown);
            let sheet = self.sheet_under(hit);
            self.set_hover(hit, sheet);
            if let Some(click) = self.hover.pending_click.take() {
                self.apply_click(click);
            }
        }
    }

    fn set_hover(&mut self, hit: Option<Hit>, sheet: Option<Selected>) {
        let before = self.hover_target();
        self.hover.hit = hit;
        self.hover.sheet = sheet;
        if self.hover_target() != before {
            self.redraw.mark(RedrawFlags::SELECTION);
        }
    }

    /// What a click would select or place a hole on: the hovered sheet,
    /// else the hovered element as the pick mode takes it.
    pub(super) fn hover_target(&self) -> Option<Selected> {
        if let Some(Waiting::Regions) = self.waiting {
            let sketch = self.last_sketch();
            return self.hover.sheet.clone().filter(|sheet| matches!(sheet, Selected::Region(of, _) if Some(*of) == sketch));
        }
        if let Some(sheet) = &self.hover.sheet {
            return Some(sheet.clone());
        }
        let hit = self.hover.hit?;
        self.pick_mode().target(hit.body, hit.element)
    }

    /// The selection's pick mode, or faces while the Hole tool waits.
    pub(super) fn pick_mode(&self) -> PickMode {
        match self.waiting {
            Some(Waiting::Hole | Waiting::Regions) => PickMode::Faces,
            Some(Waiting::Body) => PickMode::Bodies,
            Some(Waiting::Axis { .. }) | None => self.selection.mode(),
        }
    }

    /// The sheet under the cursor in front of `hit` (`Document::sheet_at`),
    /// an origin plane only near its outline where something lies behind
    /// it; none where the pick mode takes no sheets or the Hole tool waits
    /// for a face.
    fn sheet_under(&self, hit: Option<Hit>) -> Option<Selected> {
        if matches!(self.waiting, Some(Waiting::Hole)) || !self.pick_mode().picks_sheets() {
            return None;
        }
        let viewport = self.renderer.as_ref().and_then(Renderer::viewport)?;
        let (near, along) = self.view.camera.ray(viewport, [self.cursor.x, self.cursor.y])?;
        let hit = hit.map(|hit| RayHit {
            distance: (hit.point - near).dot(along) / along.dot(along),
            point: hit.point,
            precision: self.view.camera.depth_precision(hit.point),
        });
        let (_, sheet) = self.doc.sheet_at(near, along, hit, |plane| self.near_outline(plane, viewport))?;
        Some(sheet)
    }

    /// Whether the cursor lies within `PLANE_RIM` of the plane's outline on screen.
    fn near_outline(&self, plane: &PlaneHit, viewport: Rect2D) -> bool {
        let camera = &self.view.camera;
        let Some(at) = camera.project(viewport, plane.point) else {
            return false;
        };
        let rim = PLANE_RIM as f32 * self.ui.scale_factor;
        let on_screen = |edge| camera.project(viewport, edge).is_some_and(|edge| (edge - at).len() <= rim);
        plane.outline.into_iter().any(on_screen)
    }
}

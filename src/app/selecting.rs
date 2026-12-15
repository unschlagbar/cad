//! What a click or a box selects in the scene, and what the selection
//! means to the tools: the active body and solid, and the solids a
//! transform moves.

use std::sync::Arc;

use iron_oxide::primitives::Vec2;
use pyronyx::vk;
use winit::{dpi::PhysicalPosition, event_loop::ActiveEventLoop};

use super::{App, modal::Modal, redraw::RedrawFlags, waiting::Waiting};
use crate::{
    doc::{BodyId, PickMode, Recipe, Selected},
    kernel::{Element, Mesh},
    render::Lost,
};

/// A left click on the viewport, with what its modifiers ask for.
#[derive(Clone, Copy, Debug)]
pub(super) struct Click {
    /// Shift: add what is not selected, take out what is.
    pub toggle: bool,
    /// Alt: the whole chain of an edge.
    pub chain: bool,
}

impl App {
    /// A left click on the viewport selects what is under it, or places the
    /// waiting hole there, once the pick there has answered.
    pub(super) fn click(&mut self, click: Click) {
        if self.hover.stale {
            self.refresh_hover();
        }
        match self.hover.picking {
            true => self.hover.pending_click = Some(click),
            false => self.apply_click(click),
        }
    }

    pub(super) fn apply_click(&mut self, click: Click) {
        match self.waiting {
            Some(Waiting::Hole) => self.place_hole(),
            Some(Waiting::Axis { .. } | Waiting::Regions | Waiting::Body) => self.waiting_clicked(),
            None => self.select(click),
        }
    }

    fn select(&mut self, click: Click) {
        let changed = match (self.hover_target(), click) {
            (None, Click { toggle, .. }) => !toggle && self.selection.clear(),
            (Some(Selected::Element(body, Element::Edge(edge))), Click { chain: true, toggle }) => {
                let chain = self.edge_chain(body, edge);
                match toggle {
                    true if self.selection.contains(&chain[0]) => self.selection.remove(&chain),
                    true => self.selection.extend(chain),
                    false => self.selection.replace(chain),
                }
            }
            (Some(item), Click { toggle: true, .. }) => {
                self.selection.toggle(item);
                true
            }
            (Some(item), Click { toggle: false, .. }) => self.selection.replace([item]),
        };
        if changed {
            self.redraw.mark(RedrawFlags::SELECTION);
        }
    }

    /// The mesh a body shows: its shape's, or its boolean's shown mesh.
    fn body_mesh(&self, id: BodyId) -> Option<Arc<Mesh>> {
        match &self.doc.body(id)?.recipe {
            Recipe::Solid(solid) => Some(solid.source.mesh(self.doc.tolerance())),
            Recipe::Boolean { .. } => Some(self.derived.shown(id)?.mesh.clone()),
        }
    }

    /// The edge chain through `edge` of `body`, `edge` first.
    fn edge_chain(&self, body: BodyId, edge: u32) -> Vec<Selected> {
        let Some(mesh) = self.body_mesh(body) else {
            return Vec::new();
        };
        let chain = mesh.edge_chain(edge).into_iter();
        chain.map(|e| Selected::Element(body, Element::Edge(e))).collect()
    }

    /// Ends a box select: what is visible in the box becomes selected too,
    /// or with Shift, no longer is.
    pub(super) fn finish_box_select(&mut self, event_loop: &ActiveEventLoop) {
        let corners = self.selection_box();
        self.end_modal(event_loop, false);
        let (Some([a, b]), Some(renderer)) = (corners, &mut self.renderer) else {
            return;
        };
        let area = vk::Rect2D {
            offset: vk::Offset2D {
                x: a.x.min(b.x) as i32,
                y: a.y.min(b.y) as i32,
            },
            extent: vk::Extent2D {
                width: (a.x - b.x).abs() as u32 + 1,
                height: (a.y - b.y).abs() as u32 + 1,
            },
        };
        // The mixed mode boxes whole bodies.
        let boxed = match self.selection.mode() {
            PickMode::Mixed => PickMode::Bodies,
            mode => mode,
        };
        let hits = match renderer.box_pick(area, boxed, self.ui.scale_factor) {
            Ok(hits) => hits,
            Err(Lost) => return self.renderer_lost(RedrawFlags::empty()),
        };
        let items: Vec<Selected> = hits.into_iter().filter_map(|(body, element)| boxed.target(body, element)).collect();
        let changed = match self.modifiers.shift_key() {
            true => self.selection.remove(&items),
            false => self.selection.extend(items),
        };
        if changed {
            self.redraw.mark(RedrawFlags::SELECTION);
        }
    }

    /// The corners of a running box select's box, once its drag started.
    pub(super) fn selection_box(&self) -> Option<[Vec2<f32>; 2]> {
        let Some(Modal::BoxSelect { start: Some(start) }) = self.modal else {
            return None;
        };
        let corner = |p: PhysicalPosition<f64>| Vec2::new(p.x as f32, p.y as f32);
        Some([corner(start), corner(self.cursor)])
    }

    /// The body selected last.
    pub(super) fn active_body(&self) -> Option<BodyId> {
        self.selection.items().last()?.body()
    }

    /// The solid the last selected item belongs to: the body itself, or
    /// for a boolean's face, the solid the face comes from. `None` for a
    /// boolean as a whole, or its edges and vertices.
    pub(super) fn active_solid(&self) -> Option<BodyId> {
        let item = self.selection.items().last()?;
        let body = item.body()?;
        match (&self.doc.body(body)?.recipe, item) {
            (Recipe::Solid(_), _) => Some(body),
            (Recipe::Boolean { .. }, &Selected::Element(id, Element::Face(face))) => Some(self.doc.face_source(id, face)?.0),
            (Recipe::Boolean { .. }, _) => None,
        }
    }

    /// The solids a transform of the selection moves: of each item, the
    /// solid it belongs to, or all solids of a boolean as a whole.
    pub(super) fn selected_solids(&self) -> Vec<BodyId> {
        let mut solids: Vec<BodyId> = (self.selection.items().iter())
            .filter_map(|item| Some((item, item.body()?)))
            .flat_map(|(item, body)| match (self.doc.body(body).map(|b| &b.recipe), item) {
                (Some(Recipe::Boolean { .. }), &Selected::Element(id, Element::Face(face))) => {
                    self.doc.face_source(id, face).map(|(solid, _)| solid).into_iter().collect()
                }
                _ => self.doc.solids(body),
            })
            .collect();
        solids.sort_unstable();
        solids.dedup();
        solids
    }
}

//! What the viewport labels on the model, drawn through the UI's overlay so a
//! camera move never relayouts the UI tree.

use std::fmt::Write;

use iron_oxide::{
    graphics::formats::RGBA,
    primitives::Vec2,
    ui::{FontSize, Overlay, OverlayText, Stroke},
};
use pyronyx::vk::Rect2D;

use super::{Display, OrbitCamera};
use crate::{doc::Document, math::Vec3};

const LABEL: RGBA = RGBA::grey(0xe8);
const LINE: RGBA = RGBA::grey(0xd0);
/// How far above the edge the dimension line runs, relative to the edge.
const DIMENSION_OFFSET: f64 = 0.25;
/// Arrow head length, in logical pixels.
const ARROW: f32 = 9.0;
/// How far above the dimension line the label's centre sits, in physical pixels.
const LABEL_GAP: f32 = 10.0;

pub struct Annotations {
    edge: OverlayText,
    /// Reused for the label's text, so an unchanged frame allocates nothing.
    text: String,
}

impl Annotations {
    pub fn new() -> Self {
        let mut edge = OverlayText::new(FontSize::Body, LABEL);
        // The label changes while a drag changes the length; equal digits keep it still.
        edge.layout.tabular_digits = true;
        Self {
            edge,
            text: String::new(),
        }
    }

    /// Dimensions the cube's top front edge: extension lines up from its
    /// ends, an arrowed line between them, and the length in the middle.
    pub fn draw(
        &mut self,
        overlay: &mut Overlay,
        camera: &OrbitCamera,
        viewport: Rect2D,
        doc: &Document,
        display: &Display,
    ) {
        if !display.dimensions {
            return;
        }
        let edge = doc.cube_edge();
        let half = edge / 2.0;
        let lift = Vec3::Z * (edge * DIMENSION_OFFSET);
        let ends = [Vec3::new(-half, -half, half), Vec3::new(half, -half, half)];
        let project = |p| camera.project(viewport, p);
        let (Some(a), Some(b), Some(a_up), Some(b_up)) = (
            project(ends[0]),
            project(ends[1]),
            project(ends[0] + lift),
            project(ends[1] + lift),
        ) else {
            return;
        };

        let extension = Stroke::dashed(LINE, 1.0, 4.0, 3.0);
        overlay.line(a, a_up, extension);
        overlay.line(b, b_up, extension);
        let middle = (a_up + b_up) * 0.5;
        let dimension = Stroke::solid(LINE, 1.5);
        overlay.arrow(middle, a_up, ARROW, dimension);
        overlay.arrow(middle, b_up, ARROW, dimension);

        self.text.clear();
        let (value, decimals) = (display.unit.length(edge), display.decimals);
        let _ = write!(self.text, "{value:.decimals$} {}", display.unit.symbol());
        overlay.text(
            &mut self.edge,
            &self.text,
            middle - Vec2::new(0.0, LABEL_GAP),
        );
    }
}

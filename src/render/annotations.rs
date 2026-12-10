//! What the viewport draws over the model: labels, the box of a box select
//! and the guide of a running transform. Drawn through the UI's overlay, so a
//! camera move never relayouts the UI tree.

use std::fmt::Write;

use iron_oxide::{
    graphics::formats::RGBA,
    primitives::Vec2,
    ui::{FontSize, Overlay, OverlayText, Stroke},
};
use pyronyx::vk::Rect2D;

use super::{Display, OrbitCamera, gizmo::axis_color};
use crate::{
    doc::{Body, BodyId, Document, Source},
    kernel::Shape,
    math::Vec3,
};

const LABEL: RGBA = RGBA::grey(0xe8);
const LINE: RGBA = RGBA::grey(0xd0);
/// How far above the edge the dimension line runs, relative to the edge.
const DIMENSION_OFFSET: f64 = 0.25;
/// Arrow head length, in logical pixels.
const ARROW: f32 = 9.0;
/// How far above the dimension line the label's centre sits, in physical pixels.
const LABEL_GAP: f32 = 10.0;
/// Half the virtual cursor's cross, in logical pixels.
const CURSOR: f32 = 7.0;
/// How far above the virtual cursor its value sits, in logical pixels.
const VALUE_GAP: f32 = 20.0;

/// What a running transform shows: its constraint axes through the pivot,
/// the virtual cursor and the value.
pub struct ToolGuide<'a> {
    pub pivot: Vec3,
    /// Up to two axes: a direction in the model and its index (0 for X).
    pub axes: [Option<(Vec3, usize)>; 2],
    /// Physical pixels.
    pub cursor: Vec2<f32>,
    /// A line from the pivot to the cursor, which a turn or a scale is read
    /// against.
    pub to_cursor: bool,
    pub value: &'a str,
}

pub struct Annotations {
    edge: OverlayText,
    /// Reused for the label's text, so an unchanged frame allocates nothing.
    text: String,
    value: OverlayText,
}

impl Annotations {
    pub fn new() -> Self {
        let mut edge = OverlayText::new(FontSize::Body, LABEL);
        // The label changes while a drag changes the length; equal digits keep it still.
        edge.layout.tabular_digits = true;
        let mut value = OverlayText::new(FontSize::Body, LABEL);
        value.layout.tabular_digits = true;
        Self {
            edge,
            text: String::new(),
            value,
        }
    }

    /// Draws a running transform's guide.
    pub fn tool_guide(
        &mut self,
        overlay: &mut Overlay,
        camera: &OrbitCamera,
        viewport: Rect2D,
        guide: &ToolGuide,
        scale_factor: f32,
    ) {
        let pivot = camera.project(viewport, guide.pivot);
        // Across the whole viewport, whatever its size.
        let reach = (viewport.extent.width + viewport.extent.height) as f32;
        let unit = camera.world_per_pixel(viewport.extent.height, guide.pivot) * 100.0;
        for (direction, axis) in guide.axes.into_iter().flatten() {
            let (Some(a), Some(b)) = (
                pivot,
                camera.project(viewport, guide.pivot + direction * unit),
            ) else {
                continue;
            };
            let along = b - a;
            let length = (along.x * along.x + along.y * along.y).sqrt();
            // An axis along the view shows as a point.
            if length < 0.5 {
                continue;
            }
            let along = along * (reach / length);
            overlay.line(a - along, a + along, Stroke::solid(axis_color(axis), 1.5));
        }
        if let Some(pivot) = pivot
            && guide.to_cursor
        {
            overlay.line(pivot, guide.cursor, Stroke::dashed(LINE, 1.0, 4.0, 3.0));
        }
        let c = guide.cursor;
        let arm = CURSOR * scale_factor;
        let cross = Stroke::solid(LABEL, 1.5);
        overlay.line(c - Vec2::new(arm, 0.0), c + Vec2::new(arm, 0.0), cross);
        overlay.line(c - Vec2::new(0.0, arm), c + Vec2::new(0.0, arm), cross);
        let above = c - Vec2::new(0.0, VALUE_GAP * scale_factor);
        overlay.text(&mut self.value, guide.value, above);
    }

    /// Dimensions the top front edge of a box: extension lines up from its
    /// ends, an arrowed line between them, and the length in the middle, as
    /// the edge measures in the model. The box is the `active` solid, or
    /// without one the newest box that is shown on its own.
    pub fn draw(
        &mut self,
        overlay: &mut Overlay,
        camera: &OrbitCamera,
        viewport: Rect2D,
        doc: &Document,
        active: Option<BodyId>,
        display: &Display,
    ) {
        if !display.dimensions {
            return;
        }
        let as_box = |body: &Body| match body.solid()?.source {
            Source::Shape(Shape::Box { size }) => Some((body.solid()?.transform, size)),
            _ => None,
        };
        let dimensioned = match active {
            Some(id) => doc.body(id).and_then(as_box),
            None => doc.bodies().iter().rev().filter(|b| doc.top(b.id) == b.id).find_map(as_box),
        };
        let Some((transform, size)) = dimensioned else {
            return;
        };
        let matrix = transform.matrix();
        let half = size * 0.5;
        let ends = [
            Vec3::new(-half.x, -half.y, half.z),
            Vec3::new(half.x, -half.y, half.z),
        ]
        .map(|p| matrix.transform_point(p));
        let edge = (ends[1] - ends[0]).length();
        // Away from the face of the edge that is more edge-on, so the
        // dimension never lies along the view direction.
        let forward = camera.forward();
        let lift = [Vec3::Z, -Vec3::Y]
            .map(|normal| matrix.transform_vector(normal).normalize())
            .into_iter()
            .min_by(|a, b| a.dot(forward).abs().total_cmp(&b.dot(forward).abs()))
            .unwrap()
            * (edge * DIMENSION_OFFSET);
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

/// The box of a box select between the corners `a` and `b`, physical pixels.
pub fn selection_box(overlay: &mut Overlay, a: Vec2<f32>, b: Vec2<f32>) {
    let stroke = Stroke::dashed(LINE, 1.0, 4.0, 3.0);
    let corners = [a, Vec2::new(b.x, a.y), b, Vec2::new(a.x, b.y)];
    for i in 0..4 {
        overlay.line(corners[i], corners[(i + 1) % 4], stroke);
    }
}

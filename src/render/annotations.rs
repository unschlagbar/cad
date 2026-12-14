//! What the viewport draws over the model for its tools: the box of a box
//! select and the guide of a running transform or extrude. Drawn through
//! the UI's overlay, so a camera move never relayouts the UI tree.

use iron_oxide::{
    graphics::formats::RGBA,
    primitives::Vec2,
    ui::{FontSize, Overlay, OverlayText, Stroke},
};
use pyronyx::vk::Rect2D;

use super::{OrbitCamera, gizmo::axis_color};
use crate::math::Vec3;

const LABEL: RGBA = RGBA::grey(0xe8);
const LINE: RGBA = RGBA::grey(0xd0);
/// Half the virtual cursor's cross, in logical pixels.
const CURSOR: f32 = 7.0;
/// How far above the virtual cursor its value sits, in logical pixels.
const VALUE_GAP: f32 = 20.0;

/// What a running tool shows: its axes through the pivot (a transform's
/// constraint, an extrude's normal), the virtual cursor and the value.
pub struct ToolGuide<'a> {
    pub pivot: Vec3,
    /// Up to two axes: a direction in the model, and the index of the world
    /// axis (0 for X) whose colour it takes, else a neutral one.
    pub axes: [Option<(Vec3, Option<usize>)>; 2],
    /// The virtual cursor, where the value is drawn: physical pixels; none
    /// while the real cursor shows.
    pub cursor: Option<Vec2<f32>>,
    /// A line from the pivot to the cursor, which a turn or a scale is read
    /// against.
    pub to_cursor: bool,
    pub value: &'a str,
}

pub struct Annotations {
    value: OverlayText,
}

impl Annotations {
    pub fn new() -> Self {
        let mut value = OverlayText::new(FontSize::Body, LABEL);
        // The value changes while the pointer moves; equal digits keep it still.
        value.layout.tabular_digits = true;
        Self { value }
    }

    /// Draws a running tool's guide.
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
            let color = axis.map_or(LINE, axis_color);
            overlay.line(a - along, a + along, Stroke::solid(color, 1.5));
        }
        let Some(c) = guide.cursor else { return };
        if let Some(pivot) = pivot
            && guide.to_cursor
        {
            overlay.line(pivot, c, Stroke::dashed(LINE, 1.0, 4.0, 3.0));
        }
        let arm = CURSOR * scale_factor;
        let cross = Stroke::solid(LABEL, 1.5);
        overlay.line(c - Vec2::new(arm, 0.0), c + Vec2::new(arm, 0.0), cross);
        overlay.line(c - Vec2::new(0.0, arm), c + Vec2::new(0.0, arm), cross);
        let above = c - Vec2::new(0.0, VALUE_GAP * scale_factor);
        overlay.text(&mut self.value, guide.value, above);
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

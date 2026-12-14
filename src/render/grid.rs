//! The grid on a plane (the floor, a side, a sketch's), drawn in the scene
//! pass after the bodies: one triangle over the viewport, which
//! `shaders/grid.slang` turns into the plane's point under each pixel, its
//! lines and its depth.

use iron_oxide::graphics::{VkBase, as_bytes};
use pyronyx::vk;

use super::{OrbitCamera, gizmo, pipeline, pipeline::PipelineDesc, scene_pass};
use crate::math::{Mat4, Transform, Vec3};

/// A line's width, in logical pixels.
const LINE_WIDTH: f32 = 1.0;
/// How far from the eye the grid fades out, in camera distances.
const FADE: f64 = 40.0;

/// Matches `Push` in `shaders/grid.slang`.
#[repr(C)]
struct GridPush {
    eye_from_clip: [[f32; 4]; 4],
    eye: [f32; 4],
    viewport: [f32; 4],
    fade: f32,
    half_width: f32,
    x_color: u32,
    y_color: u32,
    no_axes: [f32; 4],
    target_per_pixel: f32,
}

pub struct Grid {
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
}

impl Grid {
    pub fn new(base: &VkBase, scene_pass: vk::RenderPass) -> Self {
        let layout = pipeline::push_layout(base, vk::ShaderStageFlags::Fragment, size_of::<GridPush>());
        let desc = PipelineDesc {
            spv: include_bytes!("../../spv/grid.spv"),
            vertex: c"vsmain",
            fragment: c"fsmain",
            samples: scene_pass::SAMPLES,
            bindings: &[],
            attributes: &[],
            cull: vk::CullModeFlags::None,
            depth_write: false,
            color: pipeline::Color::Blended,
        };
        let pipeline = pipeline::create(base, scene_pass, layout, &desc);
        Self { layout, pipeline }
    }

    /// Draws the grid in the XY plane of `frame` (unscaled) as `camera`
    /// sees it in `area`, its spacing a power of ten of `unit_mm`
    /// millimetres, without its axes in and near `no_axes` (lower and upper
    /// corner in the plane), so they never pass for a sketch's lines.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        cmd: vk::CommandBuffer,
        camera: &OrbitCamera,
        projection: Mat4,
        area: vk::Rect2D,
        frame: Transform,
        unit_mm: f64,
        scale_factor: f32,
        no_axes: Option<[[f64; 2]; 2]>,
    ) {
        let turn = Transform { rotation: frame.rotation, ..Transform::IDENTITY };
        let view = Mat4::look_at(Vec3::ZERO, camera.forward(), camera.right_up().1) * turn.matrix();
        let Some(eye_from_clip) = (projection * view).inverse() else { return };
        let [x, y, z] = frame.rotation.inverse().rotate(camera.eye() - frame.translation).to_f32();
        let push = GridPush {
            eye_from_clip: eye_from_clip.to_f32(),
            eye: [x, y, z, unit_mm as f32],
            viewport: [
                area.offset.x as f32,
                area.offset.y as f32,
                area.extent.width as f32,
                area.extent.height as f32,
            ],
            fade: (camera.distance * FADE) as f32,
            half_width: LINE_WIDTH * scale_factor * 0.5,
            x_color: axis_color(frame, Vec3::X),
            y_color: axis_color(frame, Vec3::Y),
            no_axes: match no_axes {
                Some([lo, hi]) => [lo[0], lo[1], hi[0], hi[1]].map(|c| c as f32),
                None => [f32::MAX, f32::MAX, -f32::MAX, -f32::MAX],
            },
            target_per_pixel: camera.world_per_pixel(area.extent.height, camera.target) as f32,
        };
        cmd.bind_pipeline(vk::PipelineBindPoint::Graphics, self.pipeline);
        // `GridPush` is f32 and u32 data without padding.
        let bytes = unsafe { as_bytes(std::slice::from_ref(&push)) };
        cmd.push_constants(self.layout, vk::ShaderStageFlags::Fragment, 0, bytes);
        cmd.draw(3, 1, 0, 0);
    }

    pub fn destroy(&self, device: &vk::Device) {
        device.destroy_pipeline(self.pipeline, None);
        device.destroy_pipeline_layout(self.layout, None);
    }
}

/// The colour the grid draws its axis along `axis` of `frame` in: the gizmo's
/// where it is a world axis, else none (alpha 0).
fn axis_color(frame: Transform, axis: Vec3) -> u32 {
    let along = frame.rotation.rotate(axis);
    let off_origin = frame.translation - along * frame.translation.dot(along);
    let world = along.iter().position(|c| c.abs() > 1.0 - 1e-9);
    match world {
        Some(i) if off_origin.length() < 1e-9 => gizmo::axis_color(i).as_u32(),
        _ => 0,
    }
}

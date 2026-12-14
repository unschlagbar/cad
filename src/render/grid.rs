//! The grid floor on Z = 0, drawn in the scene pass after the bodies: one
//! triangle over the viewport, which `shaders/grid.slang` turns into the
//! ground point under each pixel, its lines and its depth.

use iron_oxide::graphics::{VkBase, as_bytes};
use pyronyx::vk;

use super::{OrbitCamera, gizmo, pipeline, pipeline::PipelineDesc, scene_pass};
use crate::math::{Mat4, Vec3};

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
}

pub struct Grid {
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
}

impl Grid {
    pub fn new(base: &VkBase, scene_pass: vk::RenderPass) -> Self {
        let push_range = vk::PushConstantRange {
            stage_flags: vk::ShaderStageFlags::Fragment,
            offset: 0,
            size: size_of::<GridPush>() as u32,
        };
        let layout = base
            .device
            .create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo {
                    push_constant_range_count: 1,
                    push_constant_ranges: &push_range,
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        let desc = PipelineDesc {
            spv: include_bytes!("../../spv/grid.spv"),
            vertex: c"vsmain",
            fragment: c"fsmain",
            samples: scene_pass::SAMPLES,
            bindings: &[],
            attributes: &[],
            cull: vk::CullModeFlags::None,
            depth_write: false,
            blend: true,
        };
        let pipeline = pipeline::create(base, scene_pass, layout, &desc);
        Self { layout, pipeline }
    }

    /// Draws the grid of `camera` in `area`, its spacing a power of ten of
    /// `unit_mm` millimetres.
    pub fn draw(
        &self,
        cmd: vk::CommandBuffer,
        camera: &OrbitCamera,
        projection: Mat4,
        area: vk::Rect2D,
        unit_mm: f64,
        scale_factor: f32,
    ) {
        let view = Mat4::look_at(Vec3::ZERO, camera.forward(), Vec3::Z);
        let Some(eye_from_clip) = (projection * view).inverse() else { return };
        let [x, y, z] = camera.eye().to_f32();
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
            x_color: gizmo::axis_color(0).as_u32(),
            y_color: gizmo::axis_color(1).as_u32(),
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

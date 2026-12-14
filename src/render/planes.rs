//! The origin planes, drawn in the scene pass after the grid: each a
//! translucent square with an outline (`shaders/plane.slang`), depth tested
//! against the bodies, not writing depth.

use iron_oxide::graphics::{VkBase, as_bytes};
use pyronyx::vk;

use super::{Highlights, OrbitCamera, bodies, pipeline, pipeline::PipelineDesc, scene_pass};
use crate::doc::{OriginPlane, Selected};
use crate::math::{Mat4, Transform, Vec3};

/// The outline's width, in logical pixels.
const OUTLINE_WIDTH: f32 = 1.5;

/// Matches `Push` in `shaders/plane.slang`.
#[repr(C)]
struct PlanePush {
    clip_from_local: [[f32; 4]; 4],
    state: u32,
    outline: f32,
}

pub struct Planes {
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
}

impl Planes {
    pub fn new(base: &VkBase, scene_pass: vk::RenderPass) -> Self {
        let stages = vk::ShaderStageFlags::Vertex | vk::ShaderStageFlags::Fragment;
        let layout = pipeline::push_layout(base, stages, size_of::<PlanePush>());
        let desc = PipelineDesc {
            spv: include_bytes!("../../spv/plane.spv"),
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

    /// Draws the origin planes as squares of half side `half`.
    pub fn draw(
        &self,
        cmd: vk::CommandBuffer,
        camera: &OrbitCamera,
        projection: Mat4,
        half: f64,
        highlights: Highlights,
        scale_factor: f32,
    ) {
        cmd.bind_pipeline(vk::PipelineBindPoint::Graphics, self.pipeline);
        let clip_from_world = projection * camera.view();
        for plane in OriginPlane::ALL {
            let square = Transform { scale: Vec3::ONE * half, ..plane.frame() };
            let push = PlanePush {
                clip_from_local: (clip_from_world * square.matrix()).to_f32(),
                state: bodies::highlight_state(&Selected::Plane(plane), highlights),
                outline: OUTLINE_WIDTH * scale_factor,
            };
            // `PlanePush` is f32 and u32 data without padding.
            let bytes = unsafe { as_bytes(std::slice::from_ref(&push)) };
            cmd.push_constants(self.layout, vk::ShaderStageFlags::Vertex | vk::ShaderStageFlags::Fragment, 0, bytes);
            cmd.draw(6, 1, 0, 0);
        }
    }

    pub fn destroy(&self, device: &vk::Device) {
        device.destroy_pipeline(self.pipeline, None);
        device.destroy_pipeline_layout(self.layout, None);
    }
}

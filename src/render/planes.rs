//! The origin planes, drawn in the scene pass after the grid: each a
//! translucent square with an outline (`shaders/plane.slang`), depth tested
//! against the bodies. Where planes overlap, every outline shows, and of
//! the planes that are not lit only the nearest fill: the outlines are drawn
//! first, then the lit planes' fills whole, then the other fills' depth a
//! little farther back, then those fills where they are the nearest.

use iron_oxide::graphics::{VkBase, as_bytes};
use pyronyx::vk;

use super::{Highlights, OrbitCamera, bodies, pipeline, pipeline::{Color, PipelineDesc}, scene_pass};
use crate::doc::{OriginPlane, Selected};
use crate::math::{Mat4, Transform, Vec3};

/// The outline's width, in logical pixels.
const OUTLINE_WIDTH: f32 = 1.5;
/// How much farther the depth pass puts the fills, relative to their depth:
/// far above the rounding between pipelines, far below the gap between planes
/// except where they cross.
const DEPTH_PASS_SCALE: f32 = 1.0 - 1e-5;

/// Matches `PlanePush` in `shaders/plane.slang`.
#[repr(C)]
struct PlanePush {
    clip_from_local: [[f32; 4]; 4],
    state: u32,
    outline: f32,
    depth_scale: f32,
}

pub struct Planes {
    layout: vk::PipelineLayout,
    /// The outlines, the fills' depth, and the fills.
    outline: vk::Pipeline,
    depth: vk::Pipeline,
    fill: vk::Pipeline,
}

impl Planes {
    pub fn new(base: &VkBase, scene_pass: vk::RenderPass) -> Self {
        let stages = vk::ShaderStageFlags::Vertex | vk::ShaderStageFlags::Fragment;
        let layout = pipeline::push_layout(base, stages, size_of::<PlanePush>());
        let create = |fragment, depth_write, color| {
            let desc = PipelineDesc {
                spv: include_bytes!("../../spv/plane.spv"),
                vertex: c"vsmain",
                fragment,
                samples: scene_pass::SAMPLES,
                bindings: &[],
                attributes: &[],
                cull: vk::CullModeFlags::None,
                depth_write,
                color,
            };
            pipeline::create(base, scene_pass, layout, &desc)
        };
        Self {
            layout,
            outline: create(c"fsoutline", false, Color::Blended),
            depth: create(c"fsfill", true, Color::Off),
            fill: create(c"fsfill", false, Color::Blended),
        }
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
        let clip_from_world = projection * camera.view();
        let stages = vk::ShaderStageFlags::Vertex | vk::ShaderStageFlags::Fragment;
        let state = |plane| bodies::highlight_state(&Selected::Plane(plane), highlights);
        let lit = |plane| state(plane) != 0;
        let passes: [(_, f32, &dyn Fn(OriginPlane) -> bool); 4] = [
            (self.outline, 1.0, &|_| true),
            // A selected or hovered plane is never hidden by the planes in front.
            (self.fill, 1.0, &lit),
            (self.depth, DEPTH_PASS_SCALE, &|plane| !lit(plane)),
            (self.fill, 1.0, &|plane| !lit(plane)),
        ];
        for (pipeline, depth_scale, drawn) in passes {
            cmd.bind_pipeline(vk::PipelineBindPoint::Graphics, pipeline);
            for plane in OriginPlane::ALL.into_iter().filter(|&plane| drawn(plane)) {
                let square = Transform { scale: Vec3::ONE * half, ..plane.frame() };
                let push = PlanePush {
                    clip_from_local: (clip_from_world * square.matrix()).to_f32(),
                    state: state(plane),
                    outline: OUTLINE_WIDTH * scale_factor,
                    depth_scale,
                };
                // `PlanePush` is f32 and u32 data without padding.
                let bytes = unsafe { as_bytes(std::slice::from_ref(&push)) };
                cmd.push_constants(self.layout, stages, 0, bytes);
                cmd.draw(6, 1, 0, 0);
            }
        }
    }

    pub fn destroy(&self, device: &vk::Device) {
        for pipeline in [self.outline, self.depth, self.fill] {
            device.destroy_pipeline(pipeline, None);
        }
        device.destroy_pipeline_layout(self.layout, None);
    }
}

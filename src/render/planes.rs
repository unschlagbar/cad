//! The origin planes, drawn in the scene pass after the grid: each a
//! translucent square with an outline (`shaders/plane.slang`), depth tested
//! against the bodies. Each pass is one draw of all three planes, a mask
//! saying which it covers. Where planes overlap, every outline shows, and of
//! the planes that are not lit only the nearest fill: the outlines and the
//! lit planes' whole fills are drawn first, then the other fills' depth a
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
    origin: [f32; 4],
    axes: [[f32; 4]; 6],
    outline: f32,
    depth_scale: f32,
    states: u32,
    drawn: u32,
}

pub struct Planes {
    layout: vk::PipelineLayout,
    /// The outlines with the lit fills, the other fills' depth, and those fills.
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

    /// Draws the origin planes as squares of half side `half`: three draws,
    /// one when all are lit.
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
        let mut push = PlanePush {
            // The planes' frames are centred on the world's origin.
            origin: clip_from_world.to_f32()[3],
            axes: [[0.0; 4]; 6],
            outline: OUTLINE_WIDTH * scale_factor,
            depth_scale: 1.0,
            states: 0,
            drawn: 0,
        };
        let mut lit = 0;
        for (i, plane) in OriginPlane::ALL.into_iter().enumerate() {
            let square = Transform { scale: Vec3::ONE * half, ..plane.frame() };
            let [x, y, ..] = (clip_from_world * square.matrix()).to_f32();
            push.axes[2 * i] = x;
            push.axes[2 * i + 1] = y;
            let state = bodies::highlight_state(&Selected::Plane(plane), highlights);
            push.states |= state << (8 * i);
            lit |= u32::from(state != 0) << i;
        }
        let all = (1 << OriginPlane::ALL.len()) - 1;
        let passes = [(self.outline, 1.0, all), (self.depth, DEPTH_PASS_SCALE, all & !lit), (self.fill, 1.0, all & !lit)];
        let stages = vk::ShaderStageFlags::Vertex | vk::ShaderStageFlags::Fragment;
        for (pipeline, depth_scale, drawn) in passes.into_iter().filter(|&(.., drawn)| drawn != 0) {
            push.depth_scale = depth_scale;
            push.drawn = drawn;
            cmd.bind_pipeline(vk::PipelineBindPoint::Graphics, pipeline);
            // `PlanePush` is f32 and u32 data without padding.
            let bytes = unsafe { as_bytes(std::slice::from_ref(&push)) };
            cmd.push_constants(self.layout, stages, 0, bytes);
            cmd.draw(6 * OriginPlane::ALL.len() as u32, 1, 0, 0);
        }
    }

    pub fn destroy(&self, device: &vk::Device) {
        for pipeline in [self.outline, self.depth, self.fill] {
            device.destroy_pipeline(pipeline, None);
        }
        device.destroy_pipeline_layout(self.layout, None);
    }
}

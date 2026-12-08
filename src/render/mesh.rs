//! Shaded triangle meshes in the scene pass.

use std::slice;

use iron_oxide::graphics::{HostBuffer, VkBase, create_shader_modul};
use pyronyx::vk;

use super::scene_pass;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

/// Matches `Push` in `shaders/mesh.slang`.
#[repr(C)]
pub struct MeshPush {
    pub view: [[f32; 4]; 4],
    pub projection: [[f32; 4]; 4],
}

pub struct MeshPipeline {
    pipeline: vk::Pipeline,
    layout: vk::PipelineLayout,
}

impl MeshPipeline {
    pub fn new(base: &VkBase, render_pass: vk::RenderPass) -> Self {
        let device = &base.device;
        let push_range = vk::PushConstantRange {
            stage_flags: vk::ShaderStageFlags::Vertex,
            offset: 0,
            size: size_of::<MeshPush>() as u32,
        };
        let layout = device
            .create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo {
                    push_constant_range_count: 1,
                    push_constant_ranges: &push_range,
                    ..Default::default()
                },
                None,
            )
            .unwrap();

        let module = create_shader_modul(base, include_bytes!("../../spv/mesh.spv"));
        let stages = [
            vk::PipelineShaderStageCreateInfo {
                stage: vk::ShaderStageFlags::Vertex,
                module,
                name: c"vsmain".as_ptr(),
                ..Default::default()
            },
            vk::PipelineShaderStageCreateInfo {
                stage: vk::ShaderStageFlags::Fragment,
                module,
                name: c"fsmain".as_ptr(),
                ..Default::default()
            },
        ];

        let binding = vk::VertexInputBindingDescription {
            binding: 0,
            stride: size_of::<Vertex>() as u32,
            input_rate: vk::VertexInputRate::Vertex,
        };
        let attributes = [
            vk::VertexInputAttributeDescription {
                location: 0,
                binding: 0,
                format: vk::Format::R32G32B32Sfloat,
                offset: 0,
            },
            vk::VertexInputAttributeDescription {
                location: 1,
                binding: 0,
                format: vk::Format::R32G32B32Sfloat,
                offset: 12,
            },
        ];
        let vertex_input = vk::PipelineVertexInputStateCreateInfo {
            vertex_binding_description_count: 1,
            vertex_binding_descriptions: &binding,
            vertex_attribute_description_count: attributes.len() as u32,
            vertex_attribute_descriptions: attributes.as_ptr(),
            ..Default::default()
        };
        let input_assembly = vk::PipelineInputAssemblyStateCreateInfo {
            topology: vk::PrimitiveTopology::TriangleList,
            ..Default::default()
        };
        // Viewport and scissor are dynamic; only the counts matter here.
        let viewport_state = vk::PipelineViewportStateCreateInfo {
            viewport_count: 1,
            scissor_count: 1,
            ..Default::default()
        };
        let rasterizer = vk::PipelineRasterizationStateCreateInfo {
            polygon_mode: vk::PolygonMode::Fill,
            cull_mode: vk::CullModeFlags::Back,
            front_face: vk::FrontFace::CounterClockwise,
            line_width: 1.0,
            ..Default::default()
        };
        let multisample = vk::PipelineMultisampleStateCreateInfo {
            rasterization_samples: scene_pass::SAMPLES,
            min_sample_shading: 1.0,
            ..Default::default()
        };
        let depth_stencil = vk::PipelineDepthStencilStateCreateInfo {
            depth_test_enable: vk::TRUE,
            depth_write_enable: vk::TRUE,
            // Reverse Z: nearer is greater.
            depth_compare_op: vk::CompareOp::Greater,
            max_depth_bounds: 1.0,
            ..Default::default()
        };
        let blend_attachment = vk::PipelineColorBlendAttachmentState {
            color_write_mask: vk::ColorComponentFlags::RGBA,
            ..Default::default()
        };
        let color_blend = vk::PipelineColorBlendStateCreateInfo {
            attachment_count: 1,
            attachments: &blend_attachment,
            ..Default::default()
        };
        let dynamic_states = [vk::DynamicState::Viewport, vk::DynamicState::Scissor];
        let dynamic_state = vk::PipelineDynamicStateCreateInfo {
            dynamic_state_count: dynamic_states.len() as u32,
            dynamic_states: dynamic_states.as_ptr(),
            ..Default::default()
        };

        let info = vk::GraphicsPipelineCreateInfo {
            stage_count: stages.len() as u32,
            stages: stages.as_ptr(),
            vertex_input_state: &vertex_input,
            input_assembly_state: &input_assembly,
            viewport_state: &viewport_state,
            rasterization_state: &rasterizer,
            multisample_state: &multisample,
            depth_stencil_state: &depth_stencil,
            color_blend_state: &color_blend,
            dynamic_state: &dynamic_state,
            layout,
            render_pass,
            subpass: 0,
            base_pipeline_index: -1,
            ..Default::default()
        };
        let mut pipeline = vk::Pipeline::null();
        device
            .create_graphics_pipelines(
                vk::PipelineCache::null(),
                &[info],
                None,
                slice::from_mut(&mut pipeline),
            )
            .unwrap();

        device.destroy_shader_module(module, None);

        Self { pipeline, layout }
    }

    pub fn bind(&self, cmd: vk::CommandBuffer, push: &MeshPush) {
        cmd.bind_pipeline(vk::PipelineBindPoint::Graphics, self.pipeline);
        // `MeshPush` is plain f32 data without padding.
        let bytes = unsafe {
            slice::from_raw_parts(
                (push as *const MeshPush).cast::<u8>(),
                size_of::<MeshPush>(),
            )
        };
        cmd.push_constants(self.layout, vk::ShaderStageFlags::Vertex, 0, bytes);
    }

    pub fn destroy(&self, device: &vk::Device) {
        device.destroy_pipeline(self.pipeline, None);
        device.destroy_pipeline_layout(self.layout, None);
    }
}

pub struct Mesh {
    vertices: HostBuffer,
    indices: HostBuffer,
    index_count: u32,
}

impl Mesh {
    pub fn new(base: &VkBase, vertices: &[Vertex], indices: &[u32]) -> Self {
        Self {
            vertices: HostBuffer::with_data(
                base,
                vk::BufferUsageFlags::VertexBuffer,
                as_bytes(vertices),
            ),
            indices: HostBuffer::with_data(
                base,
                vk::BufferUsageFlags::IndexBuffer,
                as_bytes(indices),
            ),
            index_count: indices.len() as u32,
        }
    }

    /// The cube from -1 to 1, faces wound counter-clockwise seen from outside.
    pub fn cube(base: &VkBase) -> Self {
        // (normal, u, v) with u × v = normal.
        const FACES: [[[f32; 3]; 3]; 6] = [
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            [[-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]],
            [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
            [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
        ];
        const CORNERS: [[f32; 2]; 4] = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];

        let mut vertices = Vec::with_capacity(24);
        let mut indices = Vec::with_capacity(36);
        for [n, u, v] in FACES {
            let first = vertices.len() as u32;
            for [a, b] in CORNERS {
                let position = std::array::from_fn(|i| n[i] + a * u[i] + b * v[i]);
                vertices.push(Vertex {
                    position,
                    normal: n,
                });
            }
            indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
        }
        Self::new(base, &vertices, &indices)
    }

    pub fn draw(&self, cmd: vk::CommandBuffer) {
        cmd.bind_vertex_buffers(0, &[self.vertices.buffer], &[0]);
        cmd.bind_index_buffer(self.indices.buffer, 0, vk::IndexType::Uint32);
        cmd.draw_indexed(self.index_count, 1, 0, 0, 0);
    }

    pub fn destroy(&mut self, device: &vk::Device) {
        self.vertices.destroy(device);
        self.indices.destroy(device);
    }
}

fn as_bytes<T: Copy>(data: &[T]) -> &[u8] {
    // Only used with padding-free `repr(C)` vertex data and integers.
    unsafe { slice::from_raw_parts(data.as_ptr().cast(), size_of_val(data)) }
}

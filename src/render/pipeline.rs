//! Graphics pipelines of the scene and pick passes: reverse Z, viewport and
//! scissor dynamic.

use std::{ffi::CStr, slice};

use iron_oxide::graphics::{VkBase, create_shader_modul, spirv};
use pyronyx::vk;

/// What sets one scene pipeline apart from another.
pub struct PipelineDesc<'a> {
    /// SPIR-V with both entry points.
    pub spv: &'a [u8],
    pub vertex: &'a CStr,
    pub fragment: &'a CStr,
    pub samples: vk::SampleCountFlags,
    pub bindings: &'a [vk::VertexInputBindingDescription],
    /// Every attribute the vertex formats hold; the pipeline declares those
    /// the vertex entry point reads.
    pub attributes: &'a [vk::VertexInputAttributeDescription],
    pub cull: vk::CullModeFlags,
    pub depth_write: bool,
    pub color: Color,
}

/// What a pipeline does with its fragments' colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    /// Writes it.
    Opaque,
    /// Blends it by its alpha over what is drawn.
    Blended,
    /// Writes none: a pass for depth only.
    Off,
}

/// A pipeline layout with one range of `size` push constants for `stages`.
pub fn push_layout(base: &VkBase, stages: vk::ShaderStageFlags, size: usize) -> vk::PipelineLayout {
    let range = vk::PushConstantRange { stage_flags: stages, offset: 0, size: size as u32 };
    let info = vk::PipelineLayoutCreateInfo { push_constant_range_count: 1, push_constant_ranges: &range, ..Default::default() };
    base.device.create_pipeline_layout(&info, None).unwrap()
}

/// A vertex attribute of 32-bit floats.
pub fn attribute(
    location: u32,
    binding: u32,
    format: vk::Format,
    offset: usize,
) -> vk::VertexInputAttributeDescription {
    vk::VertexInputAttributeDescription {
        location,
        binding,
        format,
        offset: offset as u32,
    }
}

pub fn create(
    base: &VkBase,
    render_pass: vk::RenderPass,
    layout: vk::PipelineLayout,
    desc: &PipelineDesc,
) -> vk::Pipeline {
    let device = &base.device;
    let module = create_shader_modul(base, desc.spv);
    let stages = [
        vk::PipelineShaderStageCreateInfo {
            stage: vk::ShaderStageFlags::Vertex,
            module,
            name: desc.vertex.as_ptr(),
            ..Default::default()
        },
        vk::PipelineShaderStageCreateInfo {
            stage: vk::ShaderStageFlags::Fragment,
            module,
            name: desc.fragment.as_ptr(),
            ..Default::default()
        },
    ];

    let entry = desc.vertex.to_str().expect("an entry point's name is UTF-8");
    let read = spirv::input_locations(desc.spv, entry).expect("SPIR-V with the vertex entry point");
    let attributes: Vec<_> = (desc.attributes.iter()).filter(|a| read.contains(&a.location)).copied().collect();
    let vertex_input = vk::PipelineVertexInputStateCreateInfo {
        vertex_binding_description_count: desc.bindings.len() as u32,
        vertex_binding_descriptions: desc.bindings.as_ptr(),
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
        cull_mode: desc.cull,
        front_face: vk::FrontFace::CounterClockwise,
        line_width: 1.0,
        ..Default::default()
    };
    let multisample = vk::PipelineMultisampleStateCreateInfo {
        rasterization_samples: desc.samples,
        min_sample_shading: 1.0,
        ..Default::default()
    };
    let depth_stencil = vk::PipelineDepthStencilStateCreateInfo {
        depth_test_enable: vk::TRUE,
        depth_write_enable: if desc.depth_write {
            vk::TRUE
        } else {
            vk::FALSE
        },
        // Reverse Z: nearer is greater.
        depth_compare_op: vk::CompareOp::Greater,
        max_depth_bounds: 1.0,
        ..Default::default()
    };
    let blend_attachment = vk::PipelineColorBlendAttachmentState {
        blend_enable: if desc.color == Color::Blended { vk::TRUE } else { vk::FALSE },
        src_color_blend_factor: vk::BlendFactor::SrcAlpha,
        dst_color_blend_factor: vk::BlendFactor::OneMinusSrcAlpha,
        color_blend_op: vk::BlendOp::Add,
        src_alpha_blend_factor: vk::BlendFactor::One,
        dst_alpha_blend_factor: vk::BlendFactor::OneMinusSrcAlpha,
        alpha_blend_op: vk::BlendOp::Add,
        color_write_mask: match desc.color {
            Color::Off => vk::ColorComponentFlags::empty(),
            _ => vk::ColorComponentFlags::RGBA,
        },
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
    pipeline
}

//! The 3D pass: draws into multisampled color and depth images and resolves
//! into the swapchain image, limited to the viewport rectangle. The UI pass
//! then loads that image and draws over it.

use iron_oxide::graphics::{VkBase, formats::RGBA};
use pyronyx::vk::{
    self, AccessFlags, AttachmentLoadOp, AttachmentStoreOp, ImageLayout, PipelineStageFlags,
};

use super::memory::DeviceImage;

/// Every Vulkan implementation supports 4 samples for color and depth.
pub const SAMPLES: vk::SampleCountFlags = vk::SampleCountFlags::Type4;
pub const DEPTH_FORMAT: vk::Format = vk::Format::D32Sfloat;
/// The viewport's background. The swapchain is UNORM, so it shows as given.
pub const BACKGROUND: RGBA = RGBA::rgb(0x3c, 0x3b, 0x39);
/// Reverse Z: far is 0.
const CLEAR_DEPTH: f32 = 0.0;

pub struct ScenePass {
    pub render_pass: vk::RenderPass,
    color: Option<DeviceImage>,
    depth: Option<DeviceImage>,
    /// One per swapchain image; attachment 0 is that image, the resolve target.
    framebuffers: Vec<vk::Framebuffer>,
}

impl ScenePass {
    pub fn new(base: &VkBase, color_format: vk::Format) -> Self {
        Self {
            render_pass: create_render_pass(base, color_format),
            color: None,
            depth: None,
            framebuffers: Vec::new(),
        }
    }

    /// Recreates the attachments and framebuffers for a new swapchain.
    pub fn recreate(
        &mut self,
        base: &VkBase,
        color_format: vk::Format,
        extent: vk::Extent2D,
        swapchain_views: &[vk::ImageView],
    ) {
        self.destroy_targets(&base.device);

        let color = DeviceImage::attachment(
            base,
            extent,
            color_format,
            SAMPLES,
            vk::ImageUsageFlags::ColorAttachment,
            vk::ImageAspectFlags::Color,
        );
        let depth = DeviceImage::attachment(
            base,
            extent,
            DEPTH_FORMAT,
            SAMPLES,
            vk::ImageUsageFlags::DepthStencilAttachment,
            vk::ImageAspectFlags::Depth,
        );

        self.framebuffers = swapchain_views
            .iter()
            .map(|&view| {
                let attachments = [view, color.view, depth.view];
                base.device
                    .create_framebuffer(
                        &vk::FramebufferCreateInfo {
                            render_pass: self.render_pass,
                            attachment_count: attachments.len() as u32,
                            attachments: attachments.as_ptr(),
                            width: extent.width,
                            height: extent.height,
                            layers: 1,
                            ..Default::default()
                        },
                        None,
                    )
                    .unwrap()
            })
            .collect();
        self.color = Some(color);
        self.depth = Some(depth);
    }

    pub fn begin(&self, cmd: vk::CommandBuffer, image_index: u32, area: vk::Rect2D) {
        let background = BACKGROUND.as_color();
        let clear_values = [
            vk::ClearValue::default(),
            vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [background.r, background.g, background.b, background.a],
                },
            },
            vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: CLEAR_DEPTH,
                    stencil: 0,
                },
            },
        ];
        cmd.begin_render_pass(
            &vk::RenderPassBeginInfo {
                render_pass: self.render_pass,
                framebuffer: self.framebuffers[image_index as usize],
                render_area: area,
                clear_value_count: clear_values.len() as u32,
                clear_values: clear_values.as_ptr(),
                ..Default::default()
            },
            vk::SubpassContents::Inline,
        );
    }

    fn destroy_targets(&mut self, device: &vk::Device) {
        for framebuffer in self.framebuffers.drain(..) {
            device.destroy_framebuffer(framebuffer, None);
        }
        for image in [self.color.take(), self.depth.take()].into_iter().flatten() {
            image.destroy(device);
        }
    }

    pub fn destroy(&mut self, device: &vk::Device) {
        self.destroy_targets(device);
        device.destroy_render_pass(self.render_pass, None);
    }
}

fn create_render_pass(base: &VkBase, color_format: vk::Format) -> vk::RenderPass {
    let attachments = [
        // The swapchain image. Only the viewport rectangle is written; the UI
        // pass covers the rest.
        vk::AttachmentDescription {
            format: color_format,
            samples: vk::SampleCountFlags::Type1,
            load_op: AttachmentLoadOp::DontCare,
            store_op: AttachmentStoreOp::Store,
            stencil_load_op: AttachmentLoadOp::DontCare,
            stencil_store_op: AttachmentStoreOp::DontCare,
            initial_layout: ImageLayout::Undefined,
            final_layout: ImageLayout::ColorAttachmentOptimal,
            flags: vk::AttachmentDescriptionFlags::empty(),
        },
        vk::AttachmentDescription {
            format: color_format,
            samples: SAMPLES,
            load_op: AttachmentLoadOp::Clear,
            store_op: AttachmentStoreOp::DontCare,
            stencil_load_op: AttachmentLoadOp::DontCare,
            stencil_store_op: AttachmentStoreOp::DontCare,
            initial_layout: ImageLayout::Undefined,
            final_layout: ImageLayout::ColorAttachmentOptimal,
            flags: vk::AttachmentDescriptionFlags::empty(),
        },
        vk::AttachmentDescription {
            format: DEPTH_FORMAT,
            samples: SAMPLES,
            load_op: AttachmentLoadOp::Clear,
            store_op: AttachmentStoreOp::DontCare,
            stencil_load_op: AttachmentLoadOp::DontCare,
            stencil_store_op: AttachmentStoreOp::DontCare,
            initial_layout: ImageLayout::Undefined,
            final_layout: ImageLayout::DepthStencilAttachmentOptimal,
            flags: vk::AttachmentDescriptionFlags::empty(),
        },
    ];
    let resolve_ref = vk::AttachmentReference {
        attachment: 0,
        layout: ImageLayout::ColorAttachmentOptimal,
    };
    let color_ref = vk::AttachmentReference {
        attachment: 1,
        layout: ImageLayout::ColorAttachmentOptimal,
    };
    let depth_ref = vk::AttachmentReference {
        attachment: 2,
        layout: ImageLayout::DepthStencilAttachmentOptimal,
    };
    let subpass = vk::SubpassDescription {
        pipeline_bind_point: vk::PipelineBindPoint::Graphics,
        color_attachment_count: 1,
        color_attachments: &color_ref,
        resolve_attachments: &resolve_ref,
        depth_stencil_attachment: &depth_ref,
        ..Default::default()
    };
    // Waits for the acquire semaphore (color output) and for the previous
    // frame's depth writes before the attachments are cleared again.
    let dependency = vk::SubpassDependency {
        src_subpass: vk::SUBPASS_EXTERNAL,
        dst_subpass: 0,
        src_stage_mask: PipelineStageFlags::ColorAttachmentOutput
            | PipelineStageFlags::LateFragmentTests,
        src_access_mask: AccessFlags::DepthStencilAttachmentWrite,
        dst_stage_mask: PipelineStageFlags::ColorAttachmentOutput
            | PipelineStageFlags::EarlyFragmentTests,
        dst_access_mask: AccessFlags::ColorAttachmentWrite
            | AccessFlags::DepthStencilAttachmentWrite,
        dependency_flags: vk::DependencyFlags::empty(),
    };

    base.device
        .create_render_pass(
            &vk::RenderPassCreateInfo {
                attachment_count: attachments.len() as u32,
                attachments: attachments.as_ptr(),
                subpass_count: 1,
                subpasses: &subpass,
                dependency_count: 1,
                dependencies: &dependency,
                ..Default::default()
            },
            None,
        )
        .unwrap()
}

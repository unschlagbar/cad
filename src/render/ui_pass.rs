//! The UI pass: loads the swapchain image the scene pass resolved into, clears
//! what lies outside the viewport, and draws the UI over all of it.

use iron_oxide::graphics::VkBase;
use pyronyx::vk::{self, AccessFlags, ImageLayout, PipelineStageFlags, Rect2D};

/// The window's ground, #181715.
const BACKGROUND: [f32; 4] = [0.094, 0.090, 0.082, 1.0];

pub fn create_render_pass(base: &VkBase, format: vk::Format) -> vk::RenderPass {
    let color = vk::AttachmentDescription {
        format,
        samples: vk::SampleCountFlags::Type1,
        load_op: vk::AttachmentLoadOp::Load,
        store_op: vk::AttachmentStoreOp::Store,
        stencil_load_op: vk::AttachmentLoadOp::DontCare,
        stencil_store_op: vk::AttachmentStoreOp::DontCare,
        initial_layout: ImageLayout::ColorAttachmentOptimal,
        final_layout: ImageLayout::PresentSrcKHR,
        flags: vk::AttachmentDescriptionFlags::empty(),
    };
    let color_ref = vk::AttachmentReference {
        attachment: 0,
        layout: ImageLayout::ColorAttachmentOptimal,
    };
    let subpass = vk::SubpassDescription {
        pipeline_bind_point: vk::PipelineBindPoint::Graphics,
        color_attachment_count: 1,
        color_attachments: &color_ref,
        ..Default::default()
    };
    // After the scene pass's resolve, or the layout transition that stands in
    // for it when there is no viewport.
    let dependency = vk::SubpassDependency {
        src_subpass: vk::SUBPASS_EXTERNAL,
        dst_subpass: 0,
        src_stage_mask: PipelineStageFlags::ColorAttachmentOutput,
        src_access_mask: AccessFlags::ColorAttachmentWrite,
        dst_stage_mask: PipelineStageFlags::ColorAttachmentOutput,
        dst_access_mask: AccessFlags::ColorAttachmentRead | AccessFlags::ColorAttachmentWrite,
        dependency_flags: vk::DependencyFlags::empty(),
    };

    base.device
        .create_render_pass(
            &vk::RenderPassCreateInfo {
                attachment_count: 1,
                attachments: &color,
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

/// Brings a swapchain image to the layout the UI pass loads from when no
/// scene pass ran this frame. Its content is undefined; the UI pass clears it.
pub fn prepare_without_scene(cmd: vk::CommandBuffer, image: vk::Image) {
    let barrier = vk::ImageMemoryBarrier {
        src_access_mask: AccessFlags::empty(),
        dst_access_mask: AccessFlags::ColorAttachmentWrite,
        old_layout: ImageLayout::Undefined,
        new_layout: ImageLayout::ColorAttachmentOptimal,
        src_queue_family_index: vk::QUEUE_FAMILY_IGNORED,
        dst_queue_family_index: vk::QUEUE_FAMILY_IGNORED,
        image,
        subresource_range: vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::Color,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        },
        ..Default::default()
    };
    cmd.pipeline_barrier(
        PipelineStageFlags::ColorAttachmentOutput,
        PipelineStageFlags::ColorAttachmentOutput,
        vk::DependencyFlags::empty(),
        &[],
        &[],
        &[barrier],
    );
}

/// Clears the window outside `viewport` to the background. Must run inside
/// the UI pass.
pub fn clear_outside(cmd: vk::CommandBuffer, window: vk::Extent2D, viewport: Option<Rect2D>) {
    let (w, h) = (window.width as i32, window.height as i32);
    let rects = match viewport {
        None => [rect(0, 0, w, h), EMPTY, EMPTY, EMPTY],
        Some(v) => {
            let (x0, y0) = (v.offset.x, v.offset.y);
            let (x1, y1) = (x0 + v.extent.width as i32, y0 + v.extent.height as i32);
            [
                rect(0, 0, w, y0),
                rect(0, y1, w, h),
                rect(0, y0, x0, y1),
                rect(x1, y0, w, y1),
            ]
        }
    };
    let mut clear_rects = [vk::ClearRect::default(); 4];
    let mut count = 0;
    for rect in rects {
        if rect.extent.width > 0 && rect.extent.height > 0 {
            clear_rects[count] = vk::ClearRect {
                rect,
                base_array_layer: 0,
                layer_count: 1,
            };
            count += 1;
        }
    }
    if count == 0 {
        return;
    }
    let attachment = vk::ClearAttachment {
        aspect_mask: vk::ImageAspectFlags::Color,
        color_attachment: 0,
        clear_value: vk::ClearValue {
            color: vk::ClearColorValue {
                float32: BACKGROUND,
            },
        },
    };
    cmd.clear_attachments(&[attachment], &clear_rects[..count]);
}

const EMPTY: Rect2D = rect(0, 0, 0, 0);

/// From corner to corner; empty if they are not in order.
const fn rect(x0: i32, y0: i32, x1: i32, y1: i32) -> Rect2D {
    Rect2D {
        offset: vk::Offset2D { x: x0, y: y0 },
        extent: vk::Extent2D {
            width: if x1 > x0 { (x1 - x0) as u32 } else { 0 },
            height: if y1 > y0 { (y1 - y0) as u32 } else { 0 },
        },
    }
}

//! Picking: what is under the cursor or in a box, answered by an ID pass on
//! demand rather than as part of a frame. For the cursor, the bodies are drawn
//! into a one-pixel target under it, with edges and vertices widened to
//! `REACH` on each side, so the pixel itself gives the priority. Only faces write depth; edges and vertices
//! are tested against it, pulled toward the eye, and drawn after the faces, the
//! vertices last, so a visible vertex within reach wins over an edge and an
//! edge over the face, however their depths slope. The pass is submitted on its own, and
//! nothing waits for it: a GPU round trip takes about 0.5 ms, more than a pick
//! may block. Its answer is read once its fence is signalled. It draws from the
//! last frame's instance data, so it answers for the image on screen.

use std::slice;

use iron_oxide::graphics::{HostBuffer, VkBase};
use pyronyx::vk::{
    self, AccessFlags, AttachmentLoadOp, AttachmentStoreOp, BufferUsageFlags, ImageLayout,
    PipelineStageFlags,
};

use super::{Lost, check, memory::DeviceImage, scene_pass::DEPTH_FORMAT};
use crate::{kernel::Element, math::Mat4};

/// The id (two u32), then the depth as bits; the fourth channel is unused.
pub const FORMAT: vk::Format = vk::Format::R32G32B32A32Uint;
/// Bytes of a pixel in `FORMAT`.
const PIXEL: u64 = 16;
/// How close a vertex or an edge has to come to the cursor, in logical pixels.
pub const REACH: f32 = 6.0;

/// Matches `PICK_FACE`, `PICK_EDGE` and `PICK_VERTEX` in `shaders/body.slang`.
const KIND_SHIFT: u32 = 30;
const FACE: u32 = 1;
const EDGE: u32 = 2;
const VERTEX: u32 = 3;

/// What the pick pass found: an instance, the element of its mesh, and its
/// depth there.
pub struct Picked {
    pub instance: u32,
    pub element: Element,
    pub depth: f32,
}

/// An ID pass into a target of a fixed size.
pub struct Picker {
    render_pass: vk::RenderPass,
    extent: vk::Extent2D,
    color: DeviceImage,
    depth: DeviceImage,
    framebuffer: vk::Framebuffer,
    readback: HostBuffer,
    cmd: vk::CommandBuffer,
    fence: vk::Fence,
}

impl Picker {
    /// A picker drawing into `extent` pixels with `render_pass`, from
    /// [`create_render_pass`], which it does not own.
    pub fn new(
        base: &VkBase,
        cmd_pool: vk::CommandPool,
        render_pass: vk::RenderPass,
        extent: vk::Extent2D,
    ) -> Self {
        let device = &base.device;
        let color = DeviceImage::kept(
            base,
            extent,
            FORMAT,
            vk::ImageUsageFlags::TransferSrc | vk::ImageUsageFlags::ColorAttachment,
            vk::ImageAspectFlags::Color,
        );
        let depth = DeviceImage::kept(
            base,
            extent,
            DEPTH_FORMAT,
            vk::ImageUsageFlags::DepthStencilAttachment,
            vk::ImageAspectFlags::Depth,
        );
        let attachments = [color.view, depth.view];
        let framebuffer = device
            .create_framebuffer(
                &vk::FramebufferCreateInfo {
                    render_pass,
                    attachment_count: attachments.len() as u32,
                    attachments: attachments.as_ptr(),
                    width: extent.width,
                    height: extent.height,
                    layers: 1,
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        let mut readback = HostBuffer::readback(BufferUsageFlags::TransferDst);
        readback.reserve(base, extent.width as u64 * extent.height as u64 * PIXEL);

        let mut cmd = vk::CommandBuffer::default();
        let allocate_info = vk::CommandBufferAllocateInfo {
            command_pool: cmd_pool,
            level: vk::CommandBufferLevel::Primary,
            command_buffer_count: 1,
            ..Default::default()
        };
        // `cmd` holds exactly `command_buffer_count` handles.
        unsafe { device.allocate_command_buffers(&allocate_info, slice::from_mut(&mut cmd)) }
            .unwrap();
        let fence = device
            .create_fence(&vk::FenceCreateInfo::default(), None)
            .unwrap();

        let mut picker = Self {
            render_pass,
            extent,
            color,
            depth,
            framebuffer,
            readback,
            cmd,
            fence,
        };
        // The driver sets the pass up on its first submission, which would
        // cost the first pick about 0.5 ms more.
        picker
            .submit(base, |_| {})
            .and_then(|()| picker.poll(base, true))
            .expect("the GPU was lost while starting");
        picker
    }

    /// The pixel size of the pass's target.
    pub fn extent(&self) -> vk::Extent2D {
        self.extent
    }

    /// Submits the pass, with the draws `draw` records. The last pass must
    /// have been read.
    pub fn submit(
        &mut self,
        base: &VkBase,
        draw: impl FnOnce(vk::CommandBuffer),
    ) -> Result<(), Lost> {
        let cmd = self.cmd;
        cmd.reset(vk::CommandBufferResetFlags::empty()).unwrap();
        cmd.begin(&vk::CommandBufferBeginInfo {
            flags: vk::CommandBufferUsageFlags::OneTimeSubmit,
            ..Default::default()
        })
        .unwrap();

        let area = vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent: self.extent,
        };
        let clear_values = [
            vk::ClearValue {
                color: vk::ClearColorValue { uint32: [0; 4] },
            },
            vk::ClearValue {
                // Reverse Z: far is 0.
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: 0.0,
                    stencil: 0,
                },
            },
        ];
        cmd.begin_render_pass(
            &vk::RenderPassBeginInfo {
                render_pass: self.render_pass,
                framebuffer: self.framebuffer,
                render_area: area,
                clear_value_count: clear_values.len() as u32,
                clear_values: clear_values.as_ptr(),
                ..Default::default()
            },
            vk::SubpassContents::Inline,
        );
        super::set_viewport(cmd, area);
        draw(cmd);
        cmd.end_render_pass();

        let region = vk::BufferImageCopy {
            image_subresource: vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::Color,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            },
            image_extent: vk::Extent3D {
                width: self.extent.width,
                height: self.extent.height,
                depth: 1,
            },
            ..Default::default()
        };
        let layout = ImageLayout::TransferSrcOptimal;
        cmd.copy_image_to_buffer(self.color.image, layout, self.readback.buffer, &[region]);
        let to_host = vk::MemoryBarrier {
            src_access_mask: AccessFlags::TransferWrite,
            dst_access_mask: AccessFlags::HostRead,
            ..Default::default()
        };
        cmd.pipeline_barrier(
            PipelineStageFlags::Transfer,
            PipelineStageFlags::Host,
            vk::DependencyFlags::empty(),
            &[to_host],
            &[],
            &[],
        );
        cmd.end().unwrap();

        let submit = vk::SubmitInfo {
            command_buffer_count: 1,
            command_buffers: &cmd.handle(),
            ..Default::default()
        };
        check(
            base.graphics_queue.submit(&[submit], self.fence),
            "queue_submit",
        )?;
        Ok(())
    }

    /// Whether the submitted pass is done, or with `wait` once it is. Its
    /// pixels can be read once it is.
    pub fn poll(&mut self, base: &VkBase, wait: bool) -> Result<bool, Lost> {
        let device = &base.device;
        let done = match wait {
            true => device.wait_for_fences(&[self.fence], true, u64::MAX),
            false => device.get_fence_status(self.fence),
        };
        match done {
            Err(vk::Error::NotReady) => return Ok(false),
            done => check(done, "fence status")?,
        }
        device.reset_fences(&[self.fence]).unwrap();
        Ok(true)
    }

    /// What the last pass found, per pixel, row by row.
    pub fn pixels(&self) -> impl Iterator<Item = Option<Picked>> + '_ {
        let words = |pixel: &[u8]| -> [u32; 4] {
            std::array::from_fn(|i| u32::from_ne_bytes(pixel[i * 4..i * 4 + 4].try_into().unwrap()))
        };
        let count = self.extent.width as usize * self.extent.height as usize;
        self.readback.bytes()[..count * PIXEL as usize]
            .chunks_exact(PIXEL as usize)
            .map(move |pixel| decode(words(pixel)))
    }

    pub fn destroy(&mut self, device: &vk::Device) {
        device.destroy_fence(self.fence, None);
        self.readback.destroy(device);
        device.destroy_framebuffer(self.framebuffer, None);
        self.color.destroy(device);
        self.depth.destroy(device);
    }
}

/// A pixel of `FORMAT`: the instance plus one (0 for nothing), the element's
/// kind and index, and the depth's bits.
fn decode([instance, id, depth, _]: [u32; 4]) -> Option<Picked> {
    let index = id & ((1 << KIND_SHIFT) - 1);
    let element = match id >> KIND_SHIFT {
        FACE => Element::Face(index),
        EDGE => Element::Edge(index),
        VERTEX => Element::Vertex(index),
        _ => return None,
    };
    Some(Picked {
        instance: instance.checked_sub(1)?,
        element,
        depth: f32::from_bits(depth),
    })
}

/// `projection`, which fills `viewport`, narrowed to `region` (both in window
/// pixels): what lies in the region fills clip space.
pub fn region_projection(projection: Mat4, viewport: vk::Rect2D, region: vk::Rect2D) -> Mat4 {
    // Per axis, clip' = a clip + b w.
    let axis = |v_offset: i32, v_len: u32, r_offset: i32, r_len: u32| {
        let (v_len, r_len) = (v_len as f64, r_len as f64);
        let a = v_len / r_len;
        (
            a,
            (v_len + 2.0 * (v_offset - r_offset) as f64) / r_len - 1.0,
        )
    };
    let (ax, bx) = axis(
        viewport.offset.x,
        viewport.extent.width,
        region.offset.x,
        region.extent.width,
    );
    let (ay, by) = axis(
        viewport.offset.y,
        viewport.extent.height,
        region.offset.y,
        region.extent.height,
    );
    let narrow = Mat4 {
        cols: [
            [ax, 0.0, 0.0, 0.0],
            [0.0, ay, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [bx, by, 0.0, 1.0],
        ],
    };
    narrow * projection
}

/// The pick passes' render pass, shared by every [`Picker`] and the pick
/// pipelines.
pub fn create_render_pass(base: &VkBase) -> vk::RenderPass {
    let attachment = |format, store_op, final_layout| vk::AttachmentDescription {
        format,
        samples: vk::SampleCountFlags::Type1,
        load_op: AttachmentLoadOp::Clear,
        store_op,
        stencil_load_op: AttachmentLoadOp::DontCare,
        stencil_store_op: AttachmentStoreOp::DontCare,
        initial_layout: ImageLayout::Undefined,
        final_layout,
        flags: vk::AttachmentDescriptionFlags::empty(),
    };
    let attachments = [
        attachment(
            FORMAT,
            AttachmentStoreOp::Store,
            ImageLayout::TransferSrcOptimal,
        ),
        attachment(
            DEPTH_FORMAT,
            AttachmentStoreOp::DontCare,
            ImageLayout::DepthStencilAttachmentOptimal,
        ),
    ];
    let color_ref = vk::AttachmentReference {
        attachment: 0,
        layout: ImageLayout::ColorAttachmentOptimal,
    };
    let depth_ref = vk::AttachmentReference {
        attachment: 1,
        layout: ImageLayout::DepthStencilAttachmentOptimal,
    };
    let subpass = vk::SubpassDescription {
        pipeline_bind_point: vk::PipelineBindPoint::Graphics,
        color_attachment_count: 1,
        color_attachments: &color_ref,
        depth_stencil_attachment: &depth_ref,
        ..Default::default()
    };
    let attachment_stages = PipelineStageFlags::ColorAttachmentOutput
        | PipelineStageFlags::EarlyFragmentTests
        | PipelineStageFlags::LateFragmentTests;
    let attachment_writes =
        AccessFlags::ColorAttachmentWrite | AccessFlags::DepthStencilAttachmentWrite;
    let dependencies = [
        // The last pick's copy reads the ids before this one clears them.
        vk::SubpassDependency {
            src_subpass: vk::SUBPASS_EXTERNAL,
            dst_subpass: 0,
            src_stage_mask: PipelineStageFlags::Transfer,
            src_access_mask: AccessFlags::TransferRead,
            dst_stage_mask: attachment_stages,
            dst_access_mask: attachment_writes,
            dependency_flags: vk::DependencyFlags::empty(),
        },
        // The copy reads what the pass wrote.
        vk::SubpassDependency {
            src_subpass: 0,
            dst_subpass: vk::SUBPASS_EXTERNAL,
            src_stage_mask: attachment_stages,
            src_access_mask: attachment_writes,
            dst_stage_mask: PipelineStageFlags::Transfer,
            dst_access_mask: AccessFlags::TransferRead,
            dependency_flags: vk::DependencyFlags::empty(),
        },
    ];
    base.device
        .create_render_pass(
            &vk::RenderPassCreateInfo {
                attachment_count: attachments.len() as u32,
                attachments: attachments.as_ptr(),
                subpass_count: 1,
                subpasses: &subpass,
                dependency_count: dependencies.len() as u32,
                dependencies: dependencies.as_ptr(),
                ..Default::default()
            },
            None,
        )
        .unwrap()
}

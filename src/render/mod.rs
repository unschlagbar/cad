//! Owns the Vulkan device, the swapchain and the frame: one frame in flight.
//! Each frame runs the scene pass into the viewport rectangle, then the UI
//! pass over the whole window (`PLAN_M0.md`, decision A2).

mod annotations;
mod camera;
mod display;
mod gizmo;
mod memory;
mod mesh;
mod scene_pass;
mod ui_pass;

pub use camera::{OrbitCamera, ViewPreset};
pub use display::{Display, Unit};

use std::{
    ptr,
    time::{Duration, Instant},
};

use iron_oxide::primitives::Vec2;
use iron_oxide::{
    graphics::{
        DEVICE_LOCAL_SLOT, DeviceConfig, GpuPreference, HOST_VISIBLE_SLOT, Resources, Swapchain,
        VkBase, VulkanImage, intersect,
    },
    primitives::Matrix4,
    ui::{FontImage, Ui},
};
use pyronyx::khr::swapchain::{SwapchainDevice, SwapchainQueue};
use pyronyx::vk::{
    self, BufferUsageFlags, CommandBuffer, CommandPool, Extent2D, Fence, PipelineStageFlags,
    Rect2D, RenderPass, Semaphore,
};
use winit::{dpi::PhysicalPosition, window::Window};

use crate::{
    doc::Document,
    math::{Mat4, Vec3},
};

use annotations::Annotations;
use gizmo::Gizmo;
pub use gizmo::Handle;
use mesh::{Mesh, MeshPipeline, MeshPush};
use scene_pass::ScenePass;

/// The `Canvas` id of the 3D viewport.
pub const VIEWPORT_CANVAS: u16 = 1;

pub struct Renderer {
    base: VkBase,
    swapchain: Swapchain,
    swapchain_images: Vec<vk::Image>,
    ui_pass: RenderPass,
    scene: ScenePass,
    extent: Extent2D,
    /// The viewport rectangle of the last drawn frame, in physical pixels.
    viewport: Option<Rect2D>,

    cmd_pool: CommandPool,
    cmd: CommandBuffer,
    image_available: Semaphore,
    /// One per swapchain image: a semaphore may only be reused once the
    /// presentation that waited on it is done, which is known per image.
    render_finished: Vec<Semaphore>,
    in_flight: Fence,

    resources: Resources,
    font_atlas: VulkanImage,
    projection: *mut Matrix4,

    mesh_pipeline: MeshPipeline,
    cube: Mesh,
    annotations: Annotations,
    gizmo: Gizmo,
}

/// The GPU device or the window's surface is gone: a driver reset, or a GPU
/// lost during standby. Nothing drawn with this renderer can continue; the
/// caller destroys it and creates a new one.
#[derive(Debug)]
pub struct Lost;

/// Turns the errors that mean [`Lost`] into it. Any other error is a bug or
/// out of memory, and panics with `call`.
fn check<T>(result: Result<T, vk::Error>, call: &str) -> Result<T, Lost> {
    result.map_err(|e| match e {
        vk::Error::DeviceLost | vk::Error::SurfaceLostKHR => Lost,
        e => panic!("{call}: {e:?}"),
    })
}

/// CPU time of one drawn frame.
pub struct FrameTiming {
    pub ui_update: Duration,
}

impl Renderer {
    pub fn create(window: &Window, font_atlas: &FontImage) -> Self {
        let config = DeviceConfig {
            gpu: GpuPreference::Discrete,
            ..Default::default()
        };
        let (base, surface) = VkBase::create(vk::API_VERSION_1_2, c"cad", window, &config);
        let size = window.inner_size();
        let extent = Extent2D {
            width: size.width,
            height: size.height,
        };

        let swapchain = Swapchain::new(&base, vk::PresentModeKHR::Fifo, surface, extent);
        let ui_pass = ui_pass::create_render_pass(&base, swapchain.format.format);
        let scene = ScenePass::new(&base, swapchain.format.format);
        let mesh_pipeline = MeshPipeline::new(&base, scene.render_pass);
        let cube = Mesh::cube(&base);

        let cmd_pool = base
            .device
            .create_command_pool(
                &vk::CommandPoolCreateInfo {
                    flags: vk::CommandPoolCreateFlags::ResetCommandBuffer,
                    queue_family_index: base.graphics_family,
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        let mut cmd = [CommandBuffer::default()];
        let allocate_info = vk::CommandBufferAllocateInfo {
            command_pool: cmd_pool,
            level: vk::CommandBufferLevel::Primary,
            command_buffer_count: 1,
            ..Default::default()
        };
        // `cmd` holds exactly `command_buffer_count` handles.
        unsafe {
            base.device
                .allocate_command_buffers(&allocate_info, &mut cmd)
        }
        .unwrap();

        let image_available = base
            .device
            .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
            .unwrap();
        let in_flight = base
            .device
            .create_fence(
                &vk::FenceCreateInfo {
                    flags: vk::FenceCreateFlags::Signaled,
                    ..Default::default()
                },
                None,
            )
            .unwrap();

        let mut resources = Resources::new(&base);
        let font_atlas = resources.upload_font_atlas(&base, cmd_pool, font_atlas);
        // No textures yet; the atlas still has to exist for its descriptor set.
        let no_textures = resources.texture_atlas.get_pngs_const(&[]);
        resources.texture_atlas.load_directory(
            no_textures,
            &base,
            DEVICE_LOCAL_SLOT,
            cmd_pool,
            &mut resources.mem_manager,
        );

        let (uniform_buffer, _) = resources.mem_manager.create_buffer(
            &base,
            HOST_VISIBLE_SLOT,
            size_of::<Matrix4>() as u64,
            BufferUsageFlags::UniformBuffer,
        );
        let mem = &resources.mem_manager;
        let projection = mem.memory_pool[HOST_VISIBLE_SLOT]
            .as_ptr(mem.buffers.last().unwrap())
            .cast();

        let ubo_layout = Ui::create_ubo_desc_layout(&base.device);
        let img_layout = Ui::create_img_desc_layout(&base.device);
        resources.add_ui_materials(&base, extent, ui_pass, ubo_layout, img_layout);
        resources.create_desc_sets(
            &base.device,
            ubo_layout,
            img_layout,
            uniform_buffer,
            font_atlas.view,
            font_atlas.view,
            resources.texture_atlas.atlas.as_ref().unwrap().view,
        );
        base.device.destroy_descriptor_set_layout(ubo_layout, None);
        base.device.destroy_descriptor_set_layout(img_layout, None);

        let mut this = Self {
            base,
            swapchain,
            swapchain_images: Vec::new(),
            ui_pass,
            scene,
            extent,
            viewport: None,
            cmd_pool,
            cmd: cmd[0],
            image_available,
            render_finished: Vec::new(),
            in_flight,
            resources,
            font_atlas,
            projection,
            mesh_pipeline,
            cube,
            annotations: Annotations::new(),
            gizmo: Gizmo::new(Vec3::ZERO),
        };
        this.rebuild().expect("the GPU was lost while starting");
        this
    }

    pub fn resize(&mut self, extent: Extent2D) -> Result<(), Lost> {
        if extent != self.extent {
            self.extent = extent;
            self.rebuild()?;
        }
        Ok(())
    }

    /// Recreates the swapchain at the surface's current size, which becomes
    /// the extent: the window may have changed since the size the app knows.
    fn rebuild(&mut self) -> Result<(), Lost> {
        if self.extent.width == 0 || self.extent.height == 0 {
            return Ok(());
        }

        let _ = self.base.device.wait_idle();
        check(
            self.swapchain.update_caps(&self.base, self.extent),
            "surface capabilities",
        )?;
        let extent = self.swapchain.extent();
        self.extent = extent;
        // Minimized before the app heard of it.
        if extent.width == 0 || extent.height == 0 {
            return Ok(());
        }
        check(
            self.swapchain
                .recreate(&self.base, self.ui_pass, &mut [vk::ImageView::null()]),
            "create swapchain",
        )?;
        self.swapchain_images = self
            .base
            .device
            .get_swapchain_images(self.swapchain.inner)
            .unwrap();
        self.scene.recreate(
            &self.base,
            self.swapchain.format.format,
            extent,
            &self.swapchain.image_views,
        );

        let device = &self.base.device;
        while self.render_finished.len() < self.swapchain.image_views.len() {
            let semaphore = device
                .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
                .unwrap();
            self.render_finished.push(semaphore);
        }

        let projection = Matrix4::ortho(
            0.0,
            extent.width as f32,
            0.0,
            extent.height as f32,
            1000.0,
            -1000.0,
        );
        unsafe { ptr::write(self.projection, projection) };
        Ok(())
    }

    /// Moves the gizmo's hover to the cursor at `cursor`, or ends it with
    /// `None`. Returns whether it changed.
    pub fn hover_gizmo(&mut self, cursor: Option<PhysicalPosition<f64>>) -> bool {
        self.gizmo
            .hover(cursor.map(|c| Vec2::new(c.x as f32, c.y as f32)))
    }

    pub fn gizmo_hovered(&self) -> Option<Handle> {
        self.gizmo.hovered()
    }

    /// Draws and presents one frame. `Ok(None)` if nothing was presented: the
    /// window is minimized, or the swapchain was out of date and got rebuilt.
    pub fn draw_frame(
        &mut self,
        ui: &mut Ui,
        camera: &OrbitCamera,
        doc: &Document,
        display: &Display,
    ) -> Result<Option<FrameTiming>, Lost> {
        if self.extent.width == 0 || self.extent.height == 0 {
            return Ok(None);
        }
        let device = &self.base.device;

        check(
            device.wait_for_fences(&[self.in_flight], true, u64::MAX),
            "wait_for_fences",
        )?;

        let image_index = match device.acquire_next_image(
            self.swapchain.inner,
            u64::MAX,
            self.image_available,
            Fence::null(),
        ) {
            // Suboptimal arrives as Ok: the image is still usable, and the
            // present below reports it again and rebuilds.
            Ok(result) => result.value,
            Err(vk::Error::OutOfDateKHR) => {
                self.rebuild()?;
                return Ok(None);
            }
            Err(e) => check(Err(e), "acquire_next_image")?,
        };
        device.reset_fences(&[self.in_flight]).unwrap();

        let start = Instant::now();
        ui.update(&self.base, &mut self.resources);
        let ui_update = start.elapsed();

        self.viewport = self
            .resources
            .ui
            .custom_draws()
            .find(|draw| draw.id == VIEWPORT_CANVAS)
            .and_then(|draw| intersect(draw.area, draw.clip));
        match self.viewport {
            Some(viewport) => {
                let mut overlay = ui.overlay(&mut self.resources, viewport);
                self.annotations
                    .draw(&mut overlay, camera, viewport, doc, display);
                if display.gizmo {
                    self.gizmo
                        .draw(&mut overlay, camera, viewport, ui.scale_factor);
                }
                overlay.finish(&self.base);
            }
            None => self.resources.overlay.clear(),
        }
        self.record(image_index, camera, doc);

        let render_finished = self.render_finished[image_index as usize];
        let submit = vk::SubmitInfo {
            wait_semaphore_count: 1,
            wait_semaphores: &self.image_available,
            wait_dst_stage_mask: &PipelineStageFlags::ColorAttachmentOutput,
            command_buffer_count: 1,
            command_buffers: &self.cmd.handle(),
            signal_semaphore_count: 1,
            signal_semaphores: &render_finished,
            ..Default::default()
        };
        check(
            self.base.graphics_queue.submit(&[submit], self.in_flight),
            "queue_submit",
        )?;

        let present = vk::PresentInfoKHR {
            wait_semaphore_count: 1,
            wait_semaphores: &render_finished,
            swapchain_count: 1,
            swapchains: &self.swapchain.inner,
            image_indices: &image_index,
            ..Default::default()
        };
        match self.base.present_queue.present(&present) {
            Ok(()) => {}
            Err(vk::Error::OutOfDateKHR | vk::Error::SuboptimalKHR) => self.rebuild()?,
            Err(e) => check(Err(e), "queue_present")?,
        }

        Ok(Some(FrameTiming { ui_update }))
    }

    fn record(&self, image_index: u32, camera: &OrbitCamera, doc: &Document) {
        let cmd = self.cmd;
        cmd.reset(vk::CommandBufferResetFlags::empty()).unwrap();
        cmd.begin(&vk::CommandBufferBeginInfo {
            flags: vk::CommandBufferUsageFlags::OneTimeSubmit,
            ..Default::default()
        })
        .unwrap();

        match self.viewport {
            Some(area) => {
                self.scene.begin(cmd, image_index, area);
                set_viewport(cmd, area);
                let aspect = area.extent.width as f64 / area.extent.height as f64;
                let push = MeshPush {
                    // The cube mesh spans -1..1.
                    view: (camera.view() * Mat4::scale(doc.cube_edge() / 2.0)).to_f32(),
                    projection: camera.projection(aspect).to_f32(),
                };
                self.mesh_pipeline.bind(cmd, &push);
                self.cube.draw(cmd);
                cmd.end_render_pass();
            }
            None => {
                ui_pass::prepare_without_scene(cmd, self.swapchain_images[image_index as usize])
            }
        }

        let window = Rect2D {
            offset: vk::Offset2D::default(),
            extent: self.extent,
        };
        cmd.begin_render_pass(
            &vk::RenderPassBeginInfo {
                render_pass: self.ui_pass,
                framebuffer: self.swapchain.framebuffers[image_index as usize],
                render_area: window,
                ..Default::default()
            },
            vk::SubpassContents::Inline,
        );
        set_viewport(cmd, window);
        ui_pass::clear_outside(cmd, self.extent, self.viewport);
        cmd.bind_descriptor_sets(
            vk::PipelineBindPoint::Graphics,
            self.resources.materials[0].pipeline.layout,
            0,
            &[self.resources.ubo_set],
            &[],
        );
        self.resources.draw(cmd, window);
        cmd.end_render_pass();
        cmd.end().unwrap();
    }

    pub fn destroy(&mut self) {
        let device = &self.base.device;
        let _ = device.wait_idle();

        self.cube.destroy(device);
        self.mesh_pipeline.destroy(device);
        self.scene.destroy(device);
        device.destroy_image_view(self.font_atlas.view, None);
        self.resources.destroy(&self.base);
        self.swapchain.destroy(device, &self.base.instance);
        for &semaphore in &self.render_finished {
            device.destroy_semaphore(semaphore, None);
        }
        device.destroy_semaphore(self.image_available, None);
        device.destroy_fence(self.in_flight, None);
        device.destroy_command_pool(self.cmd_pool, None);
        device.destroy_render_pass(self.ui_pass, None);
        self.base.destroy();
    }
}

fn set_viewport(cmd: CommandBuffer, area: Rect2D) {
    cmd.set_scissor(0, &[area]);
    cmd.set_viewport(
        0,
        &[vk::Viewport {
            x: area.offset.x as f32,
            y: area.offset.y as f32,
            width: area.extent.width as f32,
            height: area.extent.height as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        }],
    );
}

//! Owns the Vulkan device, the swapchain and the frame: one frame in flight.
//! Each frame runs the scene pass into the viewport rectangle, then the UI
//! pass over the whole window (`PLAN_M0.md`, decision A2).

mod annotations;
mod bodies;
mod camera;
mod display;
mod gizmo;
mod gpu_time;
mod grid;
mod memory;
mod navigator;
mod planes;
pub(crate) mod pacing;
pub(crate) mod pick;
mod pipeline;
mod present;
mod scene_pass;
mod sketch;
mod ui_pass;

pub use bodies::{Highlights, SceneChanges};
pub use camera::{OrbitCamera, ViewPreset};
pub use display::{Display, Unit};
pub use gpu_time::GpuTime;
pub use present::Shown;

use std::{
    slice,
    time::{Duration, Instant},
};

use iron_oxide::primitives::Vec2;
use iron_oxide::{
    graphics::{
        DeviceConfig, HostBuffer, Resources, Swapchain, VkBase, VulkanImage, as_bytes, intersect,
        set_window_background,
    },
    primitives::Matrix4,
    ui::{FontImage, Ui},
};
use pyronyx::khr::swapchain::SwapchainDevice;
use pyronyx::vk::{
    self, BufferUsageFlags, CommandBuffer, CommandPool, Extent2D, Fence, PipelineStageFlags,
    Rect2D, RenderPass, Semaphore,
};
use winit::{dpi::PhysicalPosition, window::Window};

use crate::{
    doc::{BodyId, Derived, Document, PickMode},
    kernel::Element,
    math::{Frustum, Transform, Vec3},
};

use annotations::Annotations;
pub use annotations::ToolGuide;
use bodies::{Bodies, Part, ScenePush};
use gizmo::Gizmo;
pub use sketch::{EditedSketch, constraint_kind_icon, marks as sketch_marks};
use sketch::SketchOverlay;
pub use gizmo::Handle;
pub use navigator::NavHit;
use navigator::Navigator;
use gpu_time::GpuTimer;
use pick::Picker;
use present::Presenter;
use grid::Grid;
use planes::Planes;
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
    presenter: Presenter,
    /// `None` where the graphics queue writes no timestamps.
    gpu_timer: Option<GpuTimer>,

    resources: Resources,
    font_atlas: VulkanImage,
    /// The UI's pixel projection, a uniform buffer.
    projection: HostBuffer,

    bodies: Bodies,
    grid: Grid,
    planes: Planes,
    pick_pass: RenderPass,
    /// One pixel under the cursor.
    picker: Picker,
    /// Tiles of a box select, made on the first one.
    box_picker: Option<Picker>,
    /// The camera and viewport of the last frame that drew the scene: what
    /// the pick pass sees.
    drawn: Option<(OrbitCamera, Rect2D)>,
    /// The pick on the GPU, the one that waits for it, and the latest answer.
    pick_running: Option<PickRequest>,
    /// `Some(None)`: the latest request lies outside the image.
    pick_queued: Option<Option<PickRequest>>,
    pick_answer: Option<Option<Hit>>,
    annotations: Annotations,
    gizmo: Gizmo,
    navigator: Navigator,
    sketches: SketchOverlay,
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

/// What a frame draws besides the UI.
pub struct Scene<'a> {
    pub camera: &'a OrbitCamera,
    pub doc: &'a Document,
    /// The meshes of top booleans.
    pub derived: &'a Derived,
    pub display: &'a Display,
    pub changes: SceneChanges,
    pub highlights: Highlights<'a>,
    /// A box select's corners, in physical pixels.
    pub selection_box: Option<[Vec2<f32>; 2]>,
    /// Where the gizmo stands, if it shows.
    pub gizmo: Option<Vec3>,
    pub tool_guide: Option<ToolGuide<'a>>,
    /// The sketch being edited.
    pub sketch: Option<EditedSketch<'a>>,
    /// The frame in whose XY plane the grid lies.
    pub grid: Transform,
    /// Half the side of the origin planes.
    pub planes: f64,
}

/// What lies under the cursor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub body: BodyId,
    pub element: Element,
    /// The model point under the cursor, on what was hit.
    pub point: Vec3,
}

/// A pick as asked: the image it looks at and where, in physical pixels.
#[derive(Clone, Copy)]
struct PickRequest {
    camera: OrbitCamera,
    viewport: Rect2D,
    pixel: [i32; 2],
    reach: f32,
    mode: PickMode,
}

/// The tile size of a box select's ID pass: a box larger than one is drawn
/// tile by tile, so the readback stays small.
const BOX_TILE: u32 = 256;

/// The parts a pick in `mode` looks for, besides the faces, which are always
/// drawn because they hide what lies behind them.
fn pick_parts(mode: PickMode) -> &'static [Part] {
    match mode {
        PickMode::Mixed | PickMode::Bodies => &Part::ALL,
        PickMode::Faces => &[],
        PickMode::Edges => &[Part::Edges],
        PickMode::Vertices => &[Part::Vertices],
    }
}

/// How often the loop looks for a pick's answer, which takes about 0.5 ms.
const PICK_POLL: Duration = Duration::from_micros(250);

/// One drawn frame.
pub struct FrameTiming {
    pub ui_update: Duration,
    /// The present's id, which its [`Shown`] carries.
    pub present_id: u64,
    /// How long before its refresh the frame started; `None` unpaced.
    pub lead: Option<Duration>,
    /// The GPU's time on the frame drawn before this one.
    pub previous_gpu: Option<GpuTime>,
}

impl Renderer {
    pub fn create(window: &Window, font_atlas: &FontImage) -> Self {
        // The integrated GPU drives the displays on hybrid machines; the
        // discrete one would present through a copy (about 19 ms to the screen).
        let config = DeviceConfig::default();
        let (base, surface) = VkBase::create(vk::API_VERSION_1_2, c"cad", window, &config);
        // A live resize exposes the window's right and bottom edges, which
        // belong to the viewport.
        set_window_background(window, scene_pass::BACKGROUND);
        let size = window.inner_size();
        let extent = Extent2D {
            width: size.width,
            height: size.height,
        };

        let swapchain = Swapchain::new(&base, vk::PresentModeKHR::Fifo, surface, extent);
        let ui_pass = ui_pass::create_render_pass(&base, swapchain.format.format);
        let scene = ScenePass::new(&base, swapchain.format.format);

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
            cmd_pool,
            &mut resources.mem_manager,
        );

        let mut projection = HostBuffer::empty(BufferUsageFlags::UniformBuffer);
        projection.reserve(&base, size_of::<Matrix4>() as u64);

        let ubo_layout = Ui::create_ubo_desc_layout(&base.device);
        let img_layout = Ui::create_img_desc_layout(&base.device);
        resources.add_ui_materials(&base, extent, ui_pass, ubo_layout, img_layout);
        resources.create_desc_sets(
            &base.device,
            ubo_layout,
            img_layout,
            projection.buffer,
            font_atlas.view,
            font_atlas.view,
            resources.texture_atlas.atlas.as_ref().unwrap().view,
        );
        base.device.destroy_descriptor_set_layout(ubo_layout, None);
        base.device.destroy_descriptor_set_layout(img_layout, None);

        let pick_pass = pick::create_render_pass(&base);
        let picker = Picker::new(
            &base,
            cmd_pool,
            pick_pass,
            Extent2D {
                width: 1,
                height: 1,
            },
        );
        let bodies = Bodies::new(&base, scene.render_pass, pick_pass);
        let grid = Grid::new(&base, scene.render_pass);
        let planes = Planes::new(&base, scene.render_pass);
        let presenter = Presenter::new(&base);
        let gpu_timer = GpuTimer::new(&base);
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
            presenter,
            gpu_timer,
            resources,
            font_atlas,
            projection,
            bodies,
            grid,
            planes,
            pick_pass,
            picker,
            box_picker: None,
            drawn: None,
            pick_running: None,
            pick_queued: None,
            pick_answer: None,
            annotations: Annotations::new(),
            gizmo: Gizmo::default(),
            navigator: Navigator::default(),
            sketches: SketchOverlay::default(),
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
        self.presenter
            .swapchain_recreated(&self.base, &self.swapchain);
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
        // `Matrix4` is 16 f32 without padding.
        self.projection
            .write(0, unsafe { as_bytes(slice::from_ref(&projection)) });
        Ok(())
    }

    /// Moves the gizmo's hover to the cursor at `cursor`, or ends it with
    /// `None`. Returns whether it changed.
    pub fn hover_gizmo(&mut self, cursor: Option<PhysicalPosition<f64>>) -> bool {
        self.gizmo
            .hover(cursor.map(|c| Vec2::new(c.x as f32, c.y as f32)))
    }

    /// The viewport rectangle of the last drawn frame, in physical pixels.
    pub fn viewport(&self) -> Option<Rect2D> {
        self.viewport
    }

    pub fn gizmo_hovered(&self) -> Option<Handle> {
        self.gizmo.hovered()
    }

    /// What of the view widget lies at `cursor`, as the last frame drew it.
    pub fn navigator_hit(&self, cursor: PhysicalPosition<f64>) -> Option<NavHit> {
        self.navigator.hit(Vec2::new(cursor.x as f32, cursor.y as f32))
    }

    /// The device's name, as the driver gives it.
    pub fn gpu_name(&self) -> String {
        let name = self.base.physical_device.get_properties().device_name;
        // The driver ends the name with a zero.
        let bytes: Vec<u8> = name
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8)
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// Bytes of GPU memory the document's bodies take.
    pub fn scene_memory(&self) -> u64 {
        self.bodies.memory()
    }

    /// Draws and presents one frame. `Ok(None)` if nothing was presented: the
    /// window is minimized, or the swapchain was out of date and got rebuilt.
    pub fn draw_frame(&mut self, ui: &mut Ui, scene: &Scene) -> Result<Option<FrameTiming>, Lost> {
        let Scene {
            camera,
            doc,
            display,
            ..
        } = *scene;
        if self.extent.width == 0 || self.extent.height == 0 {
            return Ok(None);
        }
        let start = Instant::now();
        let device = &self.base.device;

        check(
            device.wait_for_fences(&[self.in_flight], true, u64::MAX),
            "wait_for_fences",
        )?;
        let previous_gpu = self
            .gpu_timer
            .as_mut()
            .and_then(|timer| timer.read(&self.base));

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
        // The pick pass reads the buffers this frame rewrites.
        self.complete_pick(true)?;
        self.bodies.update(
            &self.base,
            doc,
            scene.derived,
            &camera.view(),
            scene.changes,
            scene.highlights,
        );

        let ui_start = Instant::now();
        ui.update(&self.base, &mut self.resources);
        let ui_update = ui_start.elapsed();

        self.viewport = self
            .resources
            .ui
            .custom_draws()
            .find(|draw| draw.id == VIEWPORT_CANVAS)
            .and_then(|draw| intersect(draw.area, draw.clip));
        match self.viewport {
            Some(viewport) => {
                let mut overlay = ui.overlay(&mut self.resources, viewport);
                let edited = scene.sketch.as_ref();
                let highlights = scene.highlights;
                (self.sketches).draw(&mut overlay, camera, viewport, doc, display, highlights, edited, ui.scale_factor);
                let gizmo = scene.gizmo.filter(|_| display.gizmo);
                self.gizmo
                    .draw(&mut overlay, gizmo, camera, viewport, ui.scale_factor);
                if let Some([a, b]) = scene.selection_box {
                    annotations::selection_box(&mut overlay, a, b);
                }
                if let Some(guide) = &scene.tool_guide {
                    self.annotations.tool_guide(
                        &mut overlay,
                        camera,
                        viewport,
                        guide,
                        ui.scale_factor,
                    );
                }
                self.navigator.draw(&mut overlay, camera, viewport, ui.scale_factor);
                overlay.finish(&self.base);
            }
            None => self.resources.overlay.clear(),
        }
        self.drawn = self.viewport.map(|viewport| (*camera, viewport));
        self.record(image_index, scene, ui.scale_factor);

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

        match self.presenter.present(
            &self.base,
            &self.swapchain,
            image_index,
            render_finished,
            start,
        ) {
            Ok(()) => {}
            Err(vk::Error::OutOfDateKHR | vk::Error::SuboptimalKHR) => self.rebuild()?,
            Err(e) => check(Err(e), "queue_present")?,
        }

        Ok(Some(FrameTiming {
            ui_update,
            present_id: self.presenter.last_id(),
            lead: self.presenter.pacer.lead(start),
            previous_gpu,
        }))
    }

    /// Ends the frame: with present wait, blocks until it is on screen,
    /// which keeps at most one image queued for display.
    pub fn finish_frame(&mut self) -> Result<(), Lost> {
        self.presenter.wait_shown(&self.base, &self.swapchain)
    }

    /// When a frame wanted at `now` should start, so it shows the newest
    /// input at the next refresh it can make; `None` until the previous
    /// frame is on screen, which [`Self::poll_deadline`] wakes the loop for.
    pub fn next_frame_start(&mut self, now: Instant) -> Option<Instant> {
        self.presenter.poll(&self.base, &self.swapchain);
        self.presenter.pacer.next_start(now)
    }

    /// The display's refresh duration, as frames reaching the screen show
    /// it; `None` before they did or without present timing.
    pub fn refresh(&self) -> Option<Duration> {
        self.presenter.pacer.refresh()
    }

    /// When the loop has to wake to learn when the last frames reached the
    /// screen; `None` once it knows.
    pub fn poll_deadline(&mut self, now: Instant) -> Option<Instant> {
        self.presenter.poll_deadline(now)
    }

    /// The frames that reached the screen since the last call.
    pub fn drain_shown(&mut self) -> impl Iterator<Item = Shown> + '_ {
        self.presenter.poll(&self.base, &self.swapchain);
        self.presenter.drain_shown()
    }

    /// Asks what lies under `cursor` in the image on screen: the scene as the
    /// last frame drew it. A vertex or an edge within `pick::REACH` comes
    /// before the face. The answer comes from [`Self::take_pick`]; a newer
    /// request replaces an older one that has not been answered.
    pub fn request_pick(
        &mut self,
        cursor: PhysicalPosition<f64>,
        scale_factor: f32,
        mode: PickMode,
    ) -> Result<(), Lost> {
        self.pick_answer = None;
        let pixel = [cursor.x.floor() as i32, cursor.y.floor() as i32];
        let inside = |p: i32, offset: i32, len: u32| p >= offset && p < offset + len as i32;
        let request = self.drawn.and_then(|(camera, viewport)| {
            let inside = inside(pixel[0], viewport.offset.x, viewport.extent.width)
                && inside(pixel[1], viewport.offset.y, viewport.extent.height);
            inside.then_some(PickRequest {
                camera,
                viewport,
                pixel,
                reach: pick::REACH * scale_factor,
                mode,
            })
        });
        match (self.pick_running, request) {
            (Some(_), request) => self.pick_queued = Some(request),
            (None, Some(request)) => self.submit_pick(request)?,
            (None, None) => self.pick_answer = Some(None),
        }
        Ok(())
    }

    /// The answer to the latest [`Self::request_pick`], once there is one:
    /// what was hit, or `None` for nothing.
    pub fn take_pick(&mut self) -> Result<Option<Option<Hit>>, Lost> {
        self.complete_pick(false)?;
        if self.pick_running.is_none() {
            match self.pick_queued.take() {
                Some(Some(request)) => self.submit_pick(request)?,
                Some(None) => self.pick_answer = Some(None),
                None => {}
            }
        }
        Ok(self.pick_answer.take())
    }

    /// When the loop has to wake to look for a pick's answer.
    pub fn pick_deadline(&self, now: Instant) -> Option<Instant> {
        let waiting = self.pick_running.is_some() || self.pick_queued.is_some();
        waiting.then(|| now + PICK_POLL)
    }

    fn submit_pick(&mut self, request: PickRequest) -> Result<(), Lost> {
        let PickRequest {
            camera,
            viewport,
            pixel,
            reach,
            mode,
        } = request;
        let aspect = viewport.extent.width as f64 / viewport.extent.height as f64;
        let projection = camera.projection(aspect);
        let square = |half: i32| Rect2D {
            offset: vk::Offset2D {
                x: pixel[0] - half,
                y: pixel[1] - half,
            },
            extent: Extent2D {
                width: 2 * half as u32 + 1,
                height: 2 * half as u32 + 1,
            },
        };
        let around = pick::region_projection(projection, viewport, square(reach.ceil() as i32));
        let frustum = Frustum::from_clip(&around);
        let at = pick::region_projection(projection, viewport, square(0));
        let push = ScenePush::pick(&camera, at, self.picker.extent(), reach);
        let bodies = &self.bodies;
        let parts = pick_parts(mode);
        self.picker.submit(&self.base, |cmd| {
            bodies.draw_pick(cmd, &push, &frustum, parts)
        })?;
        self.pick_running = Some(request);
        Ok(())
    }

    /// Reads the running pick if the GPU is done with it, or with `wait` once
    /// it is. Its answer stands unless a newer request waits.
    fn complete_pick(&mut self, wait: bool) -> Result<(), Lost> {
        let Some(request) = self.pick_running else {
            return Ok(());
        };
        if !self.picker.poll(&self.base, wait)? {
            return Ok(());
        }
        let picked = self.picker.pixels().next().flatten();
        self.pick_running = None;
        if self.pick_queued.is_some() {
            return Ok(());
        }
        let PickRequest {
            camera,
            viewport,
            pixel,
            ..
        } = request;
        self.pick_answer = Some(picked.and_then(|picked| {
            let center = [pixel[0] as f64 + 0.5, pixel[1] as f64 + 0.5];
            let (body, element) = self.bodies.instance_hit(picked.instance, picked.element)?;
            Some(Hit {
                body,
                element,
                point: camera.unproject(viewport, center, picked.depth as f64)?,
            })
        }));
        Ok(())
    }

    /// What is visible in `area` (window pixels) of the image on screen:
    /// each element the parts of `mode` show there, once, by body. Blocks
    /// until the GPU has drawn it.
    pub fn box_pick(
        &mut self,
        area: Rect2D,
        mode: PickMode,
        scale_factor: f32,
    ) -> Result<Vec<(BodyId, Element)>, Lost> {
        let Some((camera, viewport)) = self.drawn else {
            return Ok(Vec::new());
        };
        let Some(area) = intersect(area, viewport) else {
            return Ok(Vec::new());
        };
        // The cursor's pick reads the same buffers; the box waits for it.
        self.complete_pick(true)?;
        let extent = Extent2D {
            width: BOX_TILE,
            height: BOX_TILE,
        };
        let (base, cmd_pool, pass) = (&self.base, self.cmd_pool, self.pick_pass);
        let picker = self
            .box_picker
            .get_or_insert_with(|| Picker::new(base, cmd_pool, pass, extent));
        let aspect = viewport.extent.width as f64 / viewport.extent.height as f64;
        let projection = camera.projection(aspect);
        let parts = pick_parts(mode);
        let mut found = std::collections::HashSet::new();
        let tiles =
            |offset: i32, len: u32| (offset..offset + len as i32).step_by(BOX_TILE as usize);
        for y in tiles(area.offset.y, area.extent.height) {
            for x in tiles(area.offset.x, area.extent.width) {
                let tile = Rect2D {
                    offset: vk::Offset2D { x, y },
                    extent,
                };
                let clip = pick::region_projection(projection, viewport, tile);
                let push = ScenePush::new(&camera, clip, extent, scale_factor);
                let frustum = Frustum::from_clip(&clip);
                let bodies = &self.bodies;
                picker.submit(&self.base, |cmd| {
                    bodies.draw_pick(cmd, &push, &frustum, parts)
                })?;
                picker.poll(&self.base, true)?;
                // The part of the tile inside the box.
                let width =
                    (area.offset.x + area.extent.width as i32 - x).min(BOX_TILE as i32) as usize;
                let height =
                    (area.offset.y + area.extent.height as i32 - y).min(BOX_TILE as i32) as usize;
                let tile = BOX_TILE as usize;
                let inside = |(i, _): &(usize, _)| i % tile < width && i / tile < height;
                let pixels = picker.pixels().enumerate().filter(inside);
                // Neighbouring pixels mostly show the same element.
                let mut last = None;
                for (_, pixel) in pixels {
                    let id = pixel.map(|p| (p.instance, p.element));
                    if id != last {
                        found.extend(id);
                        last = id;
                    }
                }
            }
        }
        let mut hits: Vec<(BodyId, Element)> = found
            .into_iter()
            .filter_map(|(instance, element)| self.bodies.instance_hit(instance, element))
            .collect();
        hits.sort_unstable_by_key(|&(body, element)| (body, element_order(element)));
        Ok(hits)
    }

    fn record(&mut self, image_index: u32, scene: &Scene, scale_factor: f32) {
        let cmd = self.cmd;
        cmd.reset(vk::CommandBufferResetFlags::empty()).unwrap();
        cmd.begin(&vk::CommandBufferBeginInfo {
            flags: vk::CommandBufferUsageFlags::OneTimeSubmit,
            ..Default::default()
        })
        .unwrap();
        if let Some(timer) = &mut self.gpu_timer {
            timer.start(cmd);
        }

        match self.viewport {
            Some(area) => {
                self.scene.begin(cmd, image_index, area);
                set_viewport(cmd, area);
                let aspect = area.extent.width as f64 / area.extent.height as f64;
                let projection = scene.camera.projection(aspect);
                let push = ScenePush::new(scene.camera, projection, area.extent, scale_factor);
                self.bodies.draw(cmd, &push, scene.highlights, scale_factor);
                let unit = scene.display.unit.to_mm(1.0);
                // In the edited sketch's plane, its axes stay clear of its geometry.
                let sketched = scene.sketch.as_ref().filter(|sketch| sketch.frame == scene.grid);
                let no_axes = sketched.and_then(|sketch| sketch.sketch.bounds());
                self.grid.draw(cmd, scene.camera, projection, area, scene.grid, unit, scale_factor, no_axes);
                self.planes.draw(cmd, scene.camera, projection, scene.planes, scene.highlights, scale_factor);
                cmd.end_render_pass();
            }
            None => {
                ui_pass::prepare_without_scene(cmd, self.swapchain_images[image_index as usize])
            }
        }
        if let Some(timer) = &self.gpu_timer {
            timer.scene_done(cmd);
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
        if let Some(timer) = &self.gpu_timer {
            timer.end(cmd);
        }
        cmd.end().unwrap();
    }

    pub fn destroy(&mut self) {
        let device = &self.base.device;
        let _ = device.wait_idle();

        self.bodies.destroy(device);
        self.grid.destroy(device);
        self.planes.destroy(device);
        self.picker.destroy(device);
        if let Some(timer) = &self.gpu_timer {
            timer.destroy(device);
        }
        if let Some(picker) = &mut self.box_picker {
            picker.destroy(device);
        }
        device.destroy_render_pass(self.pick_pass, None);
        self.scene.destroy(device);
        device.destroy_image_view(self.font_atlas.view, None);
        self.projection.destroy(device);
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

/// Sorts elements of a body: faces, edges, vertices, each by index.
fn element_order(element: Element) -> (u8, u32) {
    match element {
        Element::Face(i) => (0, i),
        Element::Edge(i) => (1, i),
        Element::Vertex(i) => (2, i),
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

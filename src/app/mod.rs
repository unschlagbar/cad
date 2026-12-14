//! The event loop. Events only mark what is dirty; `about_to_wait` requests a
//! frame when something is, and `RedrawRequested` applies the flags and draws.
//! Otherwise the loop sleeps until the next event or UI deadline.
//!
//! Input routing: a running modal gets every input event. Otherwise keys go to
//! the UI, and those it does not use to the shortcuts; pointer input goes to
//! the UI, and what lands on the viewport canvas belongs to the viewport.

mod alloc_count;
pub(crate) mod commands;
pub(crate) mod bench;
mod frame_stats;
pub(crate) mod files;
mod jobs;
mod modal;
pub(crate) mod properties;
mod redraw;
pub(crate) mod shortcuts;
pub(crate) mod sketching;
mod status;
pub(crate) mod transform;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iron_oxide::{
    primitives::Vec2,
    ui::{
        ArteryFont, FileRequest, MenuEntry, Ui, UiEvent, ValueChange, WindowCaption, shortcut_key,
    },
};
use pyronyx::vk;
use winit::{
    application::ApplicationHandler,
    dpi::{PhysicalPosition, PhysicalSize},
    event::{
        DeviceEvent, DeviceId, ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent,
    },
    event_loop::{ActiveEventLoop, ControlFlow, DeviceEvents, EventLoopProxy},
    keyboard::{Key, ModifiersState, NamedKey},
    window::{Fullscreen, Theme, Window, WindowId},
};

use crate::{
    doc::{
        Body, BodyId, Command, Derived, Document, FeatureId, FeatureKind, Hole, Mark, Op, OriginPlane, PickMode, Recipe, Selected,
        Selection, Source, op_name, select_all,
    },
    io::{self, project},
    kernel::{Element, Mesh},
    math::{Quat, Transform, Vec3},
    render::{
        Display, Handle, Highlights, Hit, Lost, OrbitCamera, Renderer, Scene, SceneChanges,
        ToolGuide, Unit, VIEWPORT_CANVAS, ViewPreset,
    },
    ui,
};
pub use bench::Bench;
use frame_stats::{FrameSample, FrameStats};
use modal::{CameraDrag, Modal, PointerGrab};
use properties::LastOp;
use redraw::{Redraw, RedrawFlags};
use shortcuts::{Action, Chord, Context, Shortcuts};
use files::Files;
use status::{Background, Hovered, StatusLine};
use transform::{Keys, Tool, TransformTool};

/// Built by `font/atlas.sh`.
pub(crate) const FONT: &[u8] = include_bytes!("../../font/harness.arfont");
pub(crate) const FONT_NAME: &str = "Inter Medium";
/// Merged into the text font, so text can hold icons (`ui::icons`).
pub(crate) const ICON_FONT: &str = "Icons";

/// What wakes the event loop from other threads.
#[derive(Debug)]
pub enum AppEvent {
    /// Derived geometry is ready (`Derived::receive`).
    GeometryReady,
    /// A file was read or written (`Files::imported`, `Files::exported`).
    FilesReady,
}

/// What can wait for unsaved changes.
enum Proceed {
    Exit,
    /// The file dialog for a project to open.
    Open,
    OpenFile(PathBuf),
}

pub struct App {
    doc: Document,
    /// The meshes of the document's booleans.
    derived: Derived,
    /// While `derived` computes: where the history was before the change
    /// that made it start, which cancelling the computation restores.
    computing_from: Option<Mark>,
    files: Files,
    /// Results of `files` are ready; they are taken once no preview runs,
    /// so a commit never folds into one.
    files_waiting: bool,
    /// The project file the document was opened from or saved to.
    project: Option<PathBuf>,
    /// What waits for unsaved changes to be saved or discarded.
    proceed: Option<Proceed>,
    /// Whether the title shows unsaved changes.
    title_modified: bool,
    /// What the last background work left to say, until the document
    /// changes again.
    notice: Option<String>,
    selection: Selection,
    display: Display,
    font: ArteryFont<'static>,
    ui: Ui,
    /// The UI's title bar in place of the system caption, where the platform allows it.
    caption: Option<WindowCaption>,
    window: Option<Window>,
    renderer: Option<Renderer>,
    /// The latest size from `Resized`, applied on the next frame.
    size: PhysicalSize<u32>,
    redraw: Redraw,
    stats: FrameStats,
    camera: OrbitCamera,
    cursor: PhysicalPosition<f64>,
    /// `cursor` moved since the UI last saw it. Moves are coalesced: the UI
    /// hit-tests once per batch of events, not once per `CursorMoved`.
    pending_move: bool,
    modifiers: ModifiersState,
    shortcuts: Shortcuts,
    modal: Option<Modal>,
    /// Held while a UI drag asks for a pointer lock.
    ui_grab: Option<PointerGrab>,
    status: StatusLine,
    /// The element under the cursor, as the image on screen shows it.
    hover: Option<Hit>,
    /// The sketch region under the cursor, in front of `hover`.
    hover_sheet: Option<Selected>,
    /// A frame changed the scene under the cursor since the last pick.
    hover_stale: bool,
    /// A pick was asked for and its answer is wanted.
    picking: bool,
    /// A click on the viewport that waits for the pick under it.
    pending_click: Option<Click>,
    /// The Hole tool waits for a click on a face: the hover sees faces only.
    placing_hole: bool,
    /// The sketch being edited; the viewport's pointer and keys go to it.
    sketching: Option<sketching::SketchMode>,
    /// The constraints the open constrain menu offers, by its item ids.
    sketch_offered: Vec<crate::sketch::Constraint>,
    /// A view change on its way: from, to, and when it started.
    view_animation: Option<(OrbitCamera, OrbitCamera, Instant)>,
    /// Where the gizmo stands: the selection's centre; none without a selection.
    gizmo_at: Option<Vec3>,
    /// A running transform's value as the overlay shows it, reused.
    tool_value: String,
    /// The active body's fields, and the body and shape kind they were
    /// built for; `None` before they were built.
    properties: ui::FieldPanel,
    /// The body and kind of shape the properties were built for (none for
    /// an import or a boolean).
    properties_for: Option<Option<(BodyId, Option<u8>)>>,
    /// The last operation's fields, while it can still be changed.
    adjust: ui::FieldPanel,
    toolbar: ui::Toolbar,
    /// The commands the open search lists, by row.
    search_actions: Vec<Action>,
    /// Whether the toolbar holds sketch mode's buttons; `None` before it was built.
    toolbar_for: Option<bool>,
    last_op: Option<LastOp>,
    /// The budget run, while `cad --bench` runs. Real input is ignored then.
    bench: Option<Bench>,
    placement: WindowPlacement,
}

/// Where and how the window opens, from the command line.
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowPlacement {
    /// The monitor it opens on, centred, by its index in winit's list.
    pub monitor: Option<usize>,
    /// Opens without taking the focus, so a test run leaves the app in use alone.
    pub background: bool,
}

/// A left click on the viewport, with what its modifiers ask for.
#[derive(Clone, Copy, Debug)]
struct Click {
    /// Shift: add what is not selected, take out what is.
    toggle: bool,
    /// Alt: the whole chain of an edge.
    chain: bool,
}

/// Touchpads scroll in pixels, and a zoom drag moves them; this many make
/// one wheel notch.
const PIXELS_PER_NOTCH: f64 = 50.0;
/// How long a view change animates.
const VIEW_ANIMATION: Duration = Duration::from_millis(150);

/// Flags whose frames move the scene under a still cursor.
const SCENE_MOVED: RedrawFlags = RedrawFlags::GEOMETRY
    .union(RedrawFlags::TRANSFORMS)
    .union(RedrawFlags::CAMERA);

impl App {
    pub fn new(bench: Option<Bench>, placement: WindowPlacement, proxy: EventLoopProxy<AppEvent>) -> Self {
        let font = ArteryFont::parse(FONT).expect("font/harness.arfont");
        let mut ui = Ui::create(
            true,
            font.combined(&[FONT_NAME, ICON_FONT])
                .unwrap_or_else(|| panic!("no {FONT_NAME:?} or {ICON_FONT:?} in the atlas")),
            ui::theme(),
        );
        // Tab enters and leaves a sketch; it moves the focus only inside the UI.
        ui.tab_enters_focus = false;
        let doc = Document::default();
        let mut camera = OrbitCamera::default();
        let (center, radius) = doc.framed();
        camera.frame(center, radius, 1.0);
        let display = Display::default();
        ui::build(&mut ui, &doc, &display);

        // A send fails only once the loop has ended, when nothing waits for it.
        let files_proxy = proxy.clone();
        let files = Files::new(move || {
            let _ = files_proxy.send_event(AppEvent::FilesReady);
        });
        let derived = Derived::new(move || {
            let _ = proxy.send_event(AppEvent::GeometryReady);
        });

        Self {
            doc,
            derived,
            files,
            files_waiting: false,
            project: None,
            proceed: None,
            title_modified: false,
            notice: None,
            selection: Selection::default(),
            display,
            font,
            ui,
            caption: None,
            window: None,
            renderer: None,
            size: PhysicalSize::default(),
            redraw: Redraw::default(),
            stats: FrameStats::default(),
            camera,
            cursor: PhysicalPosition::default(),
            pending_move: false,
            modifiers: ModifiersState::empty(),
            shortcuts: Shortcuts::default(),
            modal: None,
            ui_grab: None,
            status: StatusLine::default(),
            hover: None,
            hover_sheet: None,
            hover_stale: false,
            picking: false,
            pending_click: None,
            placing_hole: false,
            sketching: None,
            sketch_offered: Vec::new(),
            computing_from: None,
            view_animation: None,
            gizmo_at: None,
            tool_value: String::new(),
            properties: ui::properties(),
            properties_for: None,
            adjust: ui::adjust(),
            toolbar: ui::Toolbar::default(),
            search_actions: Vec::new(),
            toolbar_for: None,
            last_op: None,
            bench,
            placement,
        }
    }

    fn draw(&mut self) {
        if self.renderer.is_none() {
            return;
        }
        let flags = self.redraw.take(&self.ui);
        let hover = self.hover_target();
        let selection_box = self.selection_box();
        let moved = RedrawFlags::SELECTION | RedrawFlags::GEOMETRY | RedrawFlags::TRANSFORMS;
        // A transform hides the gizmo, and its end marks the document changed.
        if flags.intersects(moved) && self.modal.is_none() {
            // Only where a transform would move something: a region alone moves nothing.
            let movable = !self.selected_solids().is_empty();
            let selected = self.selection.bounds(&self.doc, &self.derived).filter(|_| movable);
            self.gizmo_at = selected.map(|(center, _)| center);
        }
        let (gizmo, tool_guide) = match &self.modal {
            Some(Modal::Transform { tool, .. }) => {
                self.tool_value.clear();
                tool.write_value(&mut self.tool_value, &self.display);
                let mut axes = tool.guide_axes();
                let [x, y] = tool.cursor_on_screen();
                let guide = ToolGuide {
                    pivot: tool.pivot,
                    axes: [axes.next(), axes.next()],
                    cursor: Vec2::new(x as f32, y as f32),
                    to_cursor: tool.tool != Tool::Move,
                    value: &self.tool_value,
                };
                (None, Some(guide))
            }
            _ => (self.gizmo_at.filter(|_| self.sketching.is_none()), None),
        };
        let grid = self.grid_frame();
        let Some(renderer) = &mut self.renderer else {
            return;
        };

        let allocations = alloc_count::allocations();
        let start = Instant::now();

        if flags.contains(RedrawFlags::SURFACE) {
            let extent = vk::Extent2D {
                width: self.size.width,
                height: self.size.height,
            };
            if renderer.resize(extent).is_err() {
                return self.renderer_lost(flags);
            }
            self.ui.resize(self.size.into());
        }

        let scene = Scene {
            camera: &self.camera,
            doc: &self.doc,
            derived: &self.derived,
            display: &self.display,
            changes: SceneChanges {
                geometry: flags.contains(RedrawFlags::GEOMETRY),
                placement: flags.intersects(RedrawFlags::TRANSFORMS | RedrawFlags::CAMERA),
                highlights: flags.contains(RedrawFlags::SELECTION),
            },
            highlights: Highlights {
                selection: &self.selection,
                hover: hover.as_ref(),
            },
            selection_box,
            gizmo,
            tool_guide,
            sketch: self.sketching.as_ref().map(sketching::SketchMode::edited),
            // While sketching, only on a plane parallel to the floor.
            grid,
            planes: self.sketching.is_none().then(|| self.doc.origin_plane_half()),
        };
        let timing = match renderer.draw_frame(&mut self.ui, &scene) {
            Ok(Some(timing)) => timing,
            Ok(None) => {
                // Nothing presented; try again once the surface allows it.
                self.redraw.mark(flags);
                return;
            }
            Err(Lost) => return self.renderer_lost(flags),
        };
        let frame = start.elapsed();
        let allocations = alloc_count::allocations()
            .zip(allocations)
            .map(|(after, before)| after - before);
        if renderer.finish_frame().is_err() {
            return self.renderer_lost(flags);
        }
        if flags.intersects(RedrawFlags::UI | RedrawFlags::SURFACE)
            && let Some(caption) = &self.caption
            && let Some(bar) = ui::title_bar_element(&mut self.ui)
        {
            caption.update(bar);
        }

        let sample = FrameSample {
            ui_update: timing.ui_update,
            frame,
            lead: timing.lead,
            previous_gpu: timing.previous_gpu,
            allocations,
        };
        self.hover_stale |= flags.intersects(SCENE_MOVED);
        self.stats.record(flags, sample);
        if let Some(mut bench) = self.bench.take() {
            bench.frame(flags, &sample, timing.present_id, self);
            self.bench = Some(bench);
        }
        self.collect_shown();
        println!("{}", self.stats.summary());
    }

    /// Hands the frames that reached the screen to the stats and the bench.
    fn collect_shown(&mut self) {
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        for shown in renderer.drain_shown() {
            self.stats.shown(&shown);
            if let Some(bench) = &mut self.bench {
                bench.shown(&shown);
            }
        }
    }

    /// The GPU device or the surface is gone. The renderer starts over on the
    /// same window, and the frame that failed is drawn again with everything
    /// it needs: the UI's and the scene's draw data lived in the old renderer.
    fn renderer_lost(&mut self, flags: RedrawFlags) {
        let start = Instant::now();
        if let Some(mut renderer) = self.renderer.take() {
            renderer.destroy();
        }
        if let Some(window) = &self.window {
            self.renderer = Some(Renderer::create(window, &self.font.images[0]));
        }
        println!(
            "cad: GPU device or surface lost; renderer recreated in {:.1} ms",
            start.elapsed().as_secs_f64() * 1000.0
        );
        self.ui.color_changed();
        self.redraw
            .mark(flags | RedrawFlags::SURFACE | RedrawFlags::GEOMETRY);
    }

    fn flush_move(&mut self) {
        if std::mem::take(&mut self.pending_move) {
            self.pointer_moved();
        }
    }

    /// Hover tests at `cursor`: the UI's, then the viewport's for what the
    /// UI leaves to it.
    fn pointer_moved(&mut self) {
        self.ui.pointer_moved(self.cursor);
        let over_viewport = self.ui.hovered_canvas() == Some(VIEWPORT_CANVAS);
        self.hover_viewport(over_viewport.then_some(self.cursor));
    }

    /// Hover tests the viewport at `cursor`, `None` when it is not over it:
    /// the gizmo first, then the model under it, whose answer comes later
    /// (`apply_pick`).
    fn hover_viewport(&mut self, cursor: Option<PhysicalPosition<f64>>) {
        if self.sketching.is_some() {
            return self.sketch_hover(cursor);
        }
        let mode = self.pick_mode();
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        if renderer.hover_gizmo(cursor.filter(|_| self.display.gizmo)) {
            self.redraw.mark(RedrawFlags::OVERLAY);
        }
        match cursor {
            Some(cursor) if renderer.gizmo_hovered().is_none() => {
                if renderer
                    .request_pick(cursor, self.ui.scale_factor, mode)
                    .is_err()
                {
                    return self.renderer_lost(RedrawFlags::empty());
                }
                self.picking = true;
            }
            _ => {
                self.picking = false;
                self.pending_click = None;
                self.set_hover(None, None);
            }
        }
    }

    /// Takes the answer of the last pick, if it came.
    fn apply_pick(&mut self) {
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        let answer = match renderer.take_pick() {
            Ok(answer) => answer,
            Err(Lost) => return self.renderer_lost(RedrawFlags::empty()),
        };
        if let Some(hit) = answer
            && std::mem::take(&mut self.picking)
        {
            // The pick saw the last frame; the body can be gone since.
            let shown = |hit: &Hit| self.doc.body(hit.body).is_some() && self.doc.top(hit.body) == hit.body;
            let hit = hit.filter(shown);
            let sheet = self.sheet_under(hit);
            self.set_hover(hit, sheet);
            if let Some(click) = self.pending_click.take() {
                self.apply_click(click);
            }
        }
    }

    fn set_hover(&mut self, hit: Option<Hit>, sheet: Option<Selected>) {
        let before = self.hover_target();
        self.hover = hit;
        self.hover_sheet = sheet;
        if self.hover_target() != before {
            self.redraw.mark(RedrawFlags::SELECTION);
        }
    }

    /// What a click would select or place a hole on: the hovered element
    /// as the pick mode takes it.
    fn hover_target(&self) -> Option<Selected> {
        if let Some(sheet) = &self.hover_sheet {
            return Some(sheet.clone());
        }
        let hit = self.hover?;
        self.pick_mode().target(hit.body, hit.element)
    }

    /// The sheet (a sketch region or an origin plane) under the cursor that
    /// lies no farther than `hit`, so a region on a face wins over the face;
    /// none where the pick mode takes no sheets or the Hole tool waits for a
    /// face.
    fn sheet_under(&self, hit: Option<Hit>) -> Option<Selected> {
        if self.placing_hole || !self.pick_mode().picks_sheets() {
            return None;
        }
        let viewport = self.renderer.as_ref().and_then(Renderer::viewport)?;
        let (near, along) = self.camera.ray(viewport, [self.cursor.x, self.cursor.y])?;
        let (distance, sheet) = self.doc.sheet_at(near, along)?;
        let slack = self.doc.tolerance() / along.length();
        let behind = hit.is_some_and(|hit| (hit.point - near).dot(along) / along.dot(along) + slack < distance);
        (!behind).then_some(sheet)
    }

    /// The selection's pick mode, or faces while the Hole tool waits.
    fn pick_mode(&self) -> PickMode {
        match self.placing_hole {
            true => PickMode::Faces,
            false => self.selection.mode(),
        }
    }

    /// A left click on the viewport selects what is under it, or places the
    /// waiting hole there, once the pick there has answered.
    fn click(&mut self, click: Click) {
        if self.hover_stale {
            self.refresh_hover();
        }
        match self.picking {
            true => self.pending_click = Some(click),
            false => self.apply_click(click),
        }
    }

    fn apply_click(&mut self, click: Click) {
        match self.placing_hole {
            true => self.place_hole(),
            false => self.select(click),
        }
    }

    /// Starts the Hole tool, which waits for a click on a face.
    fn start_hole(&mut self) {
        self.placing_hole = true;
        self.refresh_hover();
        self.redraw.mark(RedrawFlags::SELECTION);
    }

    fn stop_hole(&mut self) {
        if std::mem::take(&mut self.placing_hole) {
            self.refresh_hover();
            self.redraw.mark(RedrawFlags::SELECTION);
        }
    }

    /// Places a hole through the hovered face's body at the hovered point,
    /// as one step, and starts typing its diameter.
    fn place_hole(&mut self) {
        let Some(hit) = self.hover else {
            return;
        };
        let Element::Face(face) = hit.element else {
            return;
        };
        let (Some(normal), Some(bounds)) = (self.face_normal(hit.body, face, hit.point), self.doc.bounding_sphere(hit.body))
        else {
            return;
        };
        let hole = Hole::through(hit.point, normal, bounds);
        let Some(feature) = self.doc.new_hole(hit.body, hole) else {
            let name = self.doc.body(hit.body).map_or("", Body::name);
            self.notice = Some(format!("No hole: {name} is not a solid"));
            return;
        };
        self.stop_hole();
        let (at, id) = (self.doc.rollback(), feature.id);
        if self.commit(self.doc.adding(vec![feature])) {
            self.set_last_op(Some(LastOp::Hole {
                at,
                id,
                target: hit.body,
                hole,
            }));
            self.adjust.type_into(&mut self.ui, ui::Field::Diameter);
        }
    }

    /// The outward unit normal of face `face` of top body `body` at `point`,
    /// from the solid the face comes from.
    fn face_normal(&self, body: BodyId, face: u32, point: Vec3) -> Option<Vec3> {
        let (solid_id, face) = self.doc.face_source(body, face)?;
        let solid = self.doc.solid(solid_id)?;
        let local = solid.transform.matrix().inverse()?.transform_point(point);
        let n = solid.source.mesh(self.doc.tolerance()).face_normal(face, local)?;
        let [x, y, z] = solid.transform.normal_axes();
        let normal = (x * n.x + y * n.y + z * n.z).normalize();
        Some(if self.doc.subtracted(body, solid_id) { -normal } else { normal })
    }

    fn select(&mut self, click: Click) {
        let changed = match (self.hover_target(), click) {
            (None, Click { toggle, .. }) => !toggle && self.selection.clear(),
            (
                Some(Selected::Element(body, Element::Edge(edge))),
                Click {
                    chain: true,
                    toggle,
                },
            ) => {
                let chain = self.edge_chain(body, edge);
                match toggle {
                    true if self.selection.contains(&chain[0]) => self.selection.remove(&chain),
                    true => self.selection.extend(chain),
                    false => self.selection.replace(chain),
                }
            }
            (Some(item), Click { toggle: true, .. }) => {
                self.selection.toggle(item);
                true
            }
            (Some(item), Click { toggle: false, .. }) => self.selection.replace([item]),
        };
        if changed {
            self.redraw.mark(RedrawFlags::SELECTION);
        }
    }

    /// The mesh a body shows: its shape's, or its boolean's shown mesh.
    fn body_mesh(&self, id: BodyId) -> Option<Arc<Mesh>> {
        match &self.doc.body(id)?.recipe {
            Recipe::Solid(solid) => Some(solid.source.mesh(self.doc.tolerance())),
            Recipe::Boolean { .. } => Some(self.derived.shown(id)?.mesh.clone()),
        }
    }

    /// The edge chain through `edge` of `body`, `edge` first.
    fn edge_chain(&self, body: BodyId, edge: u32) -> Vec<Selected> {
        let Some(mesh) = self.body_mesh(body) else {
            return Vec::new();
        };
        let chain = mesh.edge_chain(edge).into_iter();
        chain
            .map(|e| Selected::Element(body, Element::Edge(e)))
            .collect()
    }

    /// Ends a box select: what is visible in the box becomes selected too,
    /// or with Shift, no longer is.
    fn finish_box_select(&mut self, event_loop: &ActiveEventLoop) {
        let corners = self.selection_box();
        self.end_modal(event_loop, false);
        let (Some([a, b]), Some(renderer)) = (corners, &mut self.renderer) else {
            return;
        };
        let area = vk::Rect2D {
            offset: vk::Offset2D {
                x: a.x.min(b.x) as i32,
                y: a.y.min(b.y) as i32,
            },
            extent: vk::Extent2D {
                width: (a.x - b.x).abs() as u32 + 1,
                height: (a.y - b.y).abs() as u32 + 1,
            },
        };
        let mode = self.selection.mode();
        // The mixed mode boxes whole bodies.
        let boxed = match mode {
            PickMode::Mixed => PickMode::Bodies,
            mode => mode,
        };
        let hits = match renderer.box_pick(area, boxed, self.ui.scale_factor) {
            Ok(hits) => hits,
            Err(Lost) => return self.renderer_lost(RedrawFlags::empty()),
        };
        let items: Vec<Selected> = hits
            .into_iter()
            .filter_map(|(body, element)| boxed.target(body, element))
            .collect();
        let changed = match self.modifiers.shift_key() {
            true => self.selection.remove(&items),
            false => self.selection.extend(items),
        };
        if changed {
            self.redraw.mark(RedrawFlags::SELECTION);
        }
    }

    /// The corners of a running box select's box, once its drag started.
    fn selection_box(&self) -> Option<[Vec2<f32>; 2]> {
        let Some(Modal::BoxSelect { start: Some(start) }) = self.modal else {
            return None;
        };
        let corner = |p: PhysicalPosition<f64>| Vec2::new(p.x as f32, p.y as f32);
        Some([corner(start), corner(self.cursor)])
    }

    /// Hover tests the viewport again at the cursor, after the scene moved under it.
    fn refresh_hover(&mut self) {
        self.hover_stale = false;
        let over_viewport = self.ui.hovered_canvas() == Some(VIEWPORT_CANVAS);
        self.hover_viewport(over_viewport.then_some(self.cursor));
    }

    /// Widget events from the UI's queue, drained completely.
    fn handle_ui_events(&mut self, event_loop: &ActiveEventLoop) {
        while let Some(event) = self.ui.pop_event() {
            let mut display = self.display;
            match (event.message, event.event) {
                (ui::FRAME_ALL, UiEvent::Release(MouseButton::Left)) => {
                    self.run(event_loop, Action::FrameAll);
                }
                (ui::MINIMIZE, UiEvent::Release(MouseButton::Left)) => {
                    if let Some(window) = &self.window {
                        window.set_minimized(true);
                    }
                }
                (ui::MAXIMIZE, UiEvent::Release(MouseButton::Left)) => {
                    if let Some(window) = &self.window {
                        window.set_maximized(!window.is_maximized());
                    }
                }
                (ui::CLOSE, UiEvent::Release(MouseButton::Left)) => self.ask_unsaved(event_loop, Proceed::Exit),
                (ui::ANIMATE, UiEvent::Toggle(on)) => display.animate = on,
                (ui::GIZMO, UiEvent::Toggle(on)) => display.gizmo = on,
                (ui::UNITS, UiEvent::Choice(i)) => display.unit = Unit::ALL[i],
                (ui::DECIMALS, UiEvent::Choice(i)) => display.decimals = i,
                (ui::MENU, UiEvent::Menu(id)) => self.menu_chosen(event_loop, id),
                (ui::SEARCH, UiEvent::Choice(row)) => {
                    if let Some(action) = self.searched(row) {
                        self.run(event_loop, action);
                    }
                }
                (ui::IMPORT, UiEvent::FileChosen) => {
                    if let Some(file) = self.ui.take_chosen_file() {
                        self.files.import(file);
                    }
                }
                (ui::EXPORT, UiEvent::FileChosen) => {
                    if let Some(file) = self.ui.take_chosen_file() {
                        self.export(file);
                    }
                }
                (ui::OPEN, UiEvent::FileChosen) => {
                    if let Some(file) = self.ui.take_chosen_file() {
                        self.files.open(file);
                    }
                }
                (ui::SAVE, UiEvent::FileChosen) => {
                    if let Some(file) = self.ui.take_chosen_file() {
                        self.save(file);
                    }
                }
                (message, UiEvent::Release(MouseButton::Left)) if let Some(action) = self.toolbar_action(message) => {
                    self.run(event_loop, action);
                }
                (message, UiEvent::Value(change)) => {
                    if let Some(field) = self.properties.field(message) {
                        self.edit_property(field, change);
                    } else if let Some(field) = self.adjust.field(message) {
                        self.adjust_last_op(field, change);
                    }
                }
                _ => {}
            }
            self.set_display(display);
        }
    }

    fn menu_chosen(&mut self, event_loop: &ActiveEventLoop, id: u16) {
        let action = match id {
            ui::menu::FRAME_ALL => Action::FrameAll,
            ui::menu::ORTHOGRAPHIC => Action::ToggleOrthographic,
            ui::menu::VIEW_TOP => Action::View(ViewPreset::Top),
            ui::menu::VIEW_FRONT => Action::View(ViewPreset::Front),
            ui::menu::VIEW_RIGHT => Action::View(ViewPreset::Right),
            ui::menu::VIEW_ISO => Action::View(ViewPreset::Iso),
            ui::menu::UNDO => Action::Undo,
            ui::menu::REDO => Action::Redo,
            ui::menu::PANEL => Action::TogglePanel,
            ui::menu::SELECT_ALL => Action::SelectAll,
            ui::menu::SELECT_NONE => Action::SelectNone,
            ui::menu::BOX_SELECT => Action::BoxSelect,
            ui::menu::DELETE => Action::DeleteSelected,
            ui::menu::FRAME_SELECTED => Action::FrameSelected,
            ui::menu::IMPORT => Action::Import,
            ui::menu::EXPORT => Action::Export,
            ui::menu::OPEN => Action::Open,
            ui::menu::SAVE => Action::Save,
            ui::menu::SAVE_AS => Action::SaveAs,
            ui::menu::SAVE_CHANGES => Action::Save,
            ui::menu::DISCARD_CHANGES => {
                if let Some(then) = self.proceed.take() {
                    self.go_on(event_loop, then);
                }
                return;
            }
            ui::menu::KEEP_CHANGES => {
                self.proceed = None;
                return;
            }
            id if (ui::menu::PICK_MODE..ui::menu::PICK_MODE + PickMode::ALL.len() as u16).contains(&id) => {
                match PickMode::ALL.get((id - ui::menu::PICK_MODE) as usize) {
                    // The menu checks the current mode, and choosing it keeps it.
                    Some(&mode) if mode != self.selection.mode() => Action::PickMode(mode),
                    _ => return,
                }
            }
            ui::menu::HOLE => Action::Hole,
            id if id >= ui::menu::CONSTRAIN => {
                self.sketch_constrain((id - ui::menu::CONSTRAIN) as usize);
                return;
            }
            id => {
                if let Some(&shape) = ui::ADD_SHAPES.get(id.wrapping_sub(ui::menu::ADD) as usize) {
                    let feature = self.doc.new_solid(shape, Transform::IDENTITY);
                    let (at, id) = (self.doc.rollback(), feature.id);
                    let FeatureKind::Solid(solid) = feature.kind.clone() else {
                        unreachable!("a new solid");
                    };
                    if self.commit(self.doc.adding(vec![feature])) {
                        self.set_last_op(Some(LastOp::Add { at, id, solid }));
                    }
                }
                return;
            }
        };
        self.run(event_loop, action);
    }

    /// Applies display settings, from the panel or the context menu.
    fn set_display(&mut self, display: Display) {
        if display == self.display {
            return;
        }
        self.display = display;
        ui::show_display(&mut self.ui, &display);
        // The fields show the unit and the decimals.
        self.properties_for = None;
        self.show_properties();
        let op = self.last_op.take();
        self.set_last_op(op);
        if !display.gizmo {
            self.refresh_hover();
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
    }

    /// Applies `command` as one undo step; returns whether it recorded one.
    /// The last operation is no longer the last.
    pub(crate) fn commit(&mut self, command: Command) -> bool {
        self.set_last_op(None);
        let before = self.doc.mark();
        let recorded = self.doc.commit(command);
        self.document_changed(before);
        recorded
    }

    /// Makes `op` the operation the adjust panel changes, or with `None`
    /// hides the panel.
    fn set_last_op(&mut self, op: Option<LastOp>) {
        if let Some(op) = &op {
            self.adjust
                .build(&mut self.ui, op.title(), &op.rows(), &self.display);
            self.adjust
                .show_values(&mut self.ui, &self.display, |field| op.value(field));
        }
        ui::show_adjust(&mut self.ui, op.is_some());
        self.last_op = op;
    }

    /// An edit in the last operation's panel: previews and the commit
    /// change the step in place, a cancel restores it.
    fn adjust_last_op(&mut self, field: ui::Field, change: ValueChange) {
        let Some(op) = &self.last_op else {
            return;
        };
        let changed = match change {
            ValueChange::Begin(_) => return,
            ValueChange::Preview(shown) | ValueChange::Commit(shown) => {
                op.with(field, field.model(shown, &self.display))
            }
            ValueChange::Cancel(_) => op.clone(),
        };
        self.doc.amend(changed.command());
        if let ValueChange::Commit(_) = change {
            self.last_op = Some(changed);
        }
        self.document_previewed(self.doc.mark_before_last());
    }

    /// An edit in the active solid's properties: previews, then one undo step.
    fn edit_property(&mut self, field: ui::Field, change: ValueChange) {
        let active = self.active_solid().and_then(|id| Some((self.doc.placement(id)?.0, self.doc.solid(id)?.clone())));
        let Some((id, solid)) = active else {
            return;
        };
        match change {
            ValueChange::Begin(_) => {}
            ValueChange::Preview(shown) | ValueChange::Commit(shown) => {
                let edited = properties::solid_with(&solid, field, field.model(shown, &self.display));
                let command = properties::solid_command(id, &solid, &edited);
                match change {
                    ValueChange::Commit(_) => {
                        self.commit(command);
                    }
                    _ => {
                        self.doc.preview(command);
                        self.document_previewed(self.doc.mark());
                    }
                }
            }
            ValueChange::Cancel(_) => {
                if self.doc.cancel() {
                    self.document_previewed(self.doc.mark());
                }
            }
        }
    }

    /// The body selected last.
    fn active_body(&self) -> Option<BodyId> {
        self.selection.items().last()?.body()
    }

    /// The solid the last selected item belongs to: the body itself, or
    /// for a boolean's face, the solid the face comes from. `None` for a
    /// boolean as a whole, or its edges and vertices.
    fn active_solid(&self) -> Option<BodyId> {
        let item = self.selection.items().last()?;
        let body = item.body()?;
        match (&self.doc.body(body)?.recipe, item) {
            (Recipe::Solid(_), _) => Some(body),
            (Recipe::Boolean { .. }, &Selected::Element(id, Element::Face(face))) => {
                Some(self.doc.face_source(id, face)?.0)
            }
            (Recipe::Boolean { .. }, _) => None,
        }
    }

    /// The solids a transform of the selection moves: of each item, the
    /// solid it belongs to, or all solids of a boolean as a whole.
    fn selected_solids(&self) -> Vec<BodyId> {
        let mut solids: Vec<BodyId> = self
            .selection
            .items()
            .iter()
            .filter_map(|item| Some((item, item.body()?)))
            .flat_map(|(item, body)| match (self.doc.body(body).map(|b| &b.recipe), item) {
                (Some(Recipe::Boolean { .. }), &Selected::Element(id, Element::Face(face))) => {
                    self.doc.face_source(id, face).map(|(solid, _)| solid).into_iter().collect()
                }
                _ => self.doc.solids(body),
            })
            .collect();
        solids.sort_unstable();
        solids.dedup();
        solids
    }

    /// Shows the active solid's properties, rebuilt when the solid or its
    /// kind of shape changed; for a boolean as a whole, its name.
    fn show_properties(&mut self) {
        let solid = self.active_solid().and_then(|id| Some((id, self.doc.solid(id)?.clone())));
        let boolean = match self.active_body().and_then(|id| self.doc.body(id)) {
            Some(Body {
                id,
                recipe: Recipe::Boolean { op, .. },
            }) if solid.is_none() => Some((*id, *op)),
            _ => None,
        };
        let built_for = match (&solid, boolean) {
            (Some((id, solid)), _) => Some((*id, solid.source.shape().map(|shape| shape.key().0))),
            (None, Some((id, _))) => Some((id, None)),
            (None, None) => None,
        };
        if self.properties_for != Some(built_for) {
            self.properties_for = Some(built_for);
            match (&solid, boolean) {
                (Some((_, solid)), _) => {
                    let rows = properties::solid_rows(solid);
                    self.properties
                        .build(&mut self.ui, solid.source.name(), &rows, &self.display);
                }
                (None, Some((_, op))) => self.properties.note(&mut self.ui, op_name(op)),
                (None, None) => self.properties.note(&mut self.ui, "Nothing selected"),
            }
        }
        if let Some((_, solid)) = solid {
            self.properties
                .show_values(&mut self.ui, &self.display, |field| {
                    properties::solid_value(&solid, field)
                });
        }
    }

    /// A preview or an amend changed the document from `before`: the scene
    /// shows it.
    fn document_previewed(&mut self, before: Mark) {
        self.update_derived(before);
        self.redraw
            .mark(RedrawFlags::GEOMETRY | RedrawFlags::TRANSFORMS | RedrawFlags::OVERLAY);
    }

    /// Asks for the derived meshes the document needs after a change from
    /// `before`; returns whether a shown mesh changed at once.
    fn update_derived(&mut self, before: Mark) -> bool {
        let computing = self.derived.running_since().is_some();
        let changed = self.derived.update(&self.doc);
        if self.derived.running_since().is_none() {
            self.computing_from = None;
        } else if !computing {
            self.computing_from = Some(before);
        }
        changed
    }

    /// Cancels the background work the status line shows: imports are
    /// dropped, and a computation goes with the change that started it.
    fn cancel_work(&mut self, now: Instant) {
        let mut notice = Vec::new();
        if self.files.running().is_some_and(|(.., since)| status::mentioned(since, now)) {
            let n = self.files.cancel();
            notice.push(if n == 1 { "File cancelled".to_string() } else { format!("{n} files cancelled") });
        }
        if self.derived.running_since().is_some_and(|since| status::mentioned(since, now))
            && let Some(mark) = self.computing_from.take()
        {
            let before = self.doc.mark();
            if self.doc.restore(mark) {
                self.set_last_op(None);
                self.document_changed(before);
                notice.push("Computation cancelled, its step undone (Ctrl+Y redoes it)".to_string());
            }
        }
        if !notice.is_empty() {
            self.notice = Some(notice.join("; "));
        }
    }

    /// The top bodies an export takes: the selected ones, else all.
    fn export_ids(&self) -> Vec<BodyId> {
        match self.selection.bodies() {
            selected if !selected.is_empty() => selected,
            _ => self.doc.tops().map(|body| body.id).collect(),
        }
    }

    /// The file name an export of `body` starts with: the name of the file
    /// its first solid was imported from, else its own name.
    fn export_name(&self, body: BodyId) -> String {
        let solid = self.doc.solids(body).first().and_then(|&id| self.doc.solid(id));
        let name = match solid.map(|solid| &solid.source) {
            Some(Source::Import(import)) => &import.name,
            _ => self.doc.body(body).map_or("model", |body| body.name()),
        };
        let stem = Path::new(name).file_stem().map_or(name.into(), |stem| stem.to_string_lossy());
        format!("{stem}.stl")
    }

    /// Saves the document as a project to `file` on a thread.
    fn save(&mut self, file: PathBuf) {
        let features = self.doc.features().to_vec();
        self.files.save(file, self.doc.mark(), self.doc.tolerance(), features, self.doc.rollback());
    }

    /// Goes on with `then` once the document has no unsaved changes, else
    /// asks whether to save them first.
    fn ask_unsaved(&mut self, event_loop: &ActiveEventLoop, then: Proceed) {
        if !self.doc.modified() {
            return self.go_on(event_loop, then);
        }
        self.proceed = Some(then);
        let name = self.project.as_deref().and_then(Path::file_name);
        let name = name.map_or("The model".into(), |name| name.to_string_lossy());
        let center = Vec2::new(self.size.width as f32 / 2.0, self.size.height as f32 / 2.0);
        self.ui.open_menu(ui::unsaved_menu(&name), center, ui::MENU);
    }

    fn go_on(&mut self, event_loop: &ActiveEventLoop, then: Proceed) {
        match then {
            Proceed::Exit => event_loop.exit(),
            Proceed::Open => {
                let request = FileRequest {
                    title: "Open a project".into(),
                    directory: self.files.folder().to_owned(),
                    extensions: &[project::EXTENSION],
                    name: String::new(),
                    save: false,
                };
                self.ui.open_file_dialog(request, ui::OPEN);
            }
            Proceed::OpenFile(path) => self.files.open(path),
        }
    }

    /// Makes `doc` the document, with nothing selected, and frames it. The
    /// old document's derived meshes are forgotten, because its body ids
    /// may name other recipes in the new one.
    fn replace_document(&mut self, doc: Document) {
        self.doc = doc;
        self.derived.reset();
        self.selection.clear();
        self.hover = None;
        self.hover_sheet = None;
        self.hover_stale = true;
        self.pending_click = None;
        self.computing_from = None;
        self.set_last_op(None);
        self.document_changed(self.doc.mark());
        self.redraw.mark(RedrawFlags::SELECTION);
        self.frame_view(self.doc.framed());
    }

    /// The project file the document belongs to, shown in the title.
    fn set_project(&mut self, path: Option<PathBuf>) {
        self.project = path;
        self.show_title();
    }

    /// The project's name in the title, marked while it has unsaved changes.
    fn show_title(&mut self) {
        self.title_modified = self.doc.modified();
        let name = self.project.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy());
        let mark = if self.title_modified { "*" } else { "" };
        let title = name.map_or(format!("CAD{mark}"), |name| format!("{name}{mark} - CAD"));
        ui::show_title(&mut self.ui, &title);
        if let Some(window) = &self.window {
            window.set_title(&title);
        }
    }

    /// Writes the bodies an export takes to `file` on a thread, or says why not.
    fn export(&mut self, file: PathBuf) {
        match files::export_bodies(&self.doc, &self.derived, &self.export_ids()) {
            Ok(bodies) => self.files.export(file, bodies),
            Err(reason) => self.notice = Some(reason),
        }
    }

    /// The document changed: its history and the scene show it, and what
    /// went drops out of the selection.
    fn document_changed(&mut self, before: Mark) {
        self.notice = None;
        if let Some(mode) = &mut self.sketching
            && !mode.refresh(&self.doc)
        {
            self.leave_sketch();
        }
        self.refresh_sketch_snaps();
        ui::show_history(&mut self.ui, &self.doc);
        self.update_derived(before);
        if self.selection.retain(&self.doc, &self.derived) {
            self.redraw.mark(RedrawFlags::SELECTION);
        }
        self.redraw
            .mark(RedrawFlags::GEOMETRY | RedrawFlags::TRANSFORMS | RedrawFlags::OVERLAY);
    }

    /// Takes the files that are done: an opened project replaces the
    /// document, an import adds its body as its own step, selected and
    /// framed, and the status line says what each found.
    fn files_ready(&mut self, event_loop: &ActiveEventLoop) {
        for saved in self.files.saved() {
            self.notice = Some(match saved.result {
                Ok((path, mark)) => {
                    self.doc.saved_at(mark);
                    self.set_project(Some(path));
                    if let Some(then) = self.proceed.take() {
                        self.go_on(event_loop, then);
                    }
                    format!("Saved {}", saved.name)
                }
                Err(reason) => {
                    self.proceed = None;
                    format!("{} was not saved: {reason}", saved.name)
                }
            });
        }
        for opened in self.files.opened() {
            match opened.result {
                Ok((path, doc)) => {
                    self.replace_document(doc);
                    self.set_project(Some(path));
                    self.notice = Some(format!("Opened {}", opened.name));
                }
                Err(reason) => self.notice = Some(format!("{} could not be opened: {reason}", opened.name)),
            }
        }
        for exported in self.files.exported() {
            self.notice = Some(files::export_summary(&exported));
        }
        for imported in self.files.imported() {
            let summary = files::import_summary(&imported);
            if let Ok((mesh, report)) = imported.result {
                let feature = self.doc.new_import(imported.name, mesh, report);
                let id = feature.id.body();
                if self.commit(self.doc.adding(vec![feature])) {
                    self.selection.replace([Selected::Body(id)]);
                    self.redraw.mark(RedrawFlags::SELECTION);
                    if let Some(sphere) = self.doc.bounding_sphere(id) {
                        self.frame_view(sphere);
                    }
                }
            }
            self.notice = Some(summary);
        }
    }

    /// Takes the derived meshes that are ready: the scene and the selection
    /// follow them.
    fn geometry_ready(&mut self) {
        if !self.derived.receive() {
            return;
        }
        if self.derived.running_since().is_none() {
            self.computing_from = None;
        }
        self.selection.retain(&self.doc, &self.derived);
        self.refresh_sketch_snaps();
        self.redraw
            .mark(RedrawFlags::GEOMETRY | RedrawFlags::SELECTION | RedrawFlags::OVERLAY);
    }

    /// Starts or ends the pointer grab a UI drag asks for.
    fn sync_ui_grab(&mut self, event_loop: &ActiveEventLoop) {
        let Some(window) = &self.window else {
            return;
        };
        match (&self.ui_grab, self.ui.pointer_lock_requested()) {
            (None, true) => {
                self.ui_grab = Some(PointerGrab::start(window, event_loop, self.cursor));
                self.ui.set_pointer_locked(true);
            }
            (Some(grab), false) => {
                grab.end(window, event_loop);
                self.cursor = grab.origin;
                self.ui_grab = None;
                self.pointer_moved();
            }
            _ => {}
        }
    }

    /// Runs the action bound to `key`, if any. A bound chord is swallowed
    /// whole, its releases and repeats included; returns whether it was.
    fn shortcut(&mut self, event_loop: &ActiveEventLoop, key: &KeyEvent) -> bool {
        let Some(code) = shortcut_key(key) else {
            return false;
        };
        let mut chord = Chord {
            key: code,
            modifiers: self.modifiers,
        };
        let contexts = match &self.modal {
            Some(modal) => modal.contexts(),
            None if self.sketching.is_some() => &[Context::Sketch, Context::Global],
            None => &[Context::Scene, Context::Global],
        };
        // A transform reads Ctrl and Shift as held keys, snap and fine
        // steps; only an axis key takes Shift, for a plane.
        if contexts == [Context::Transform] {
            chord.modifiers.remove(ModifiersState::CONTROL);
            if !shortcuts::AXIS_KEYS.contains(&code) {
                chord.modifiers.remove(ModifiersState::SHIFT);
            }
        }
        let action = self.shortcuts.lookup(contexts, chord);
        let Some(action) = action else {
            return false;
        };
        if key.state == ElementState::Pressed && !key.repeat {
            self.run(event_loop, action);
        }
        true
    }

    /// Turns the view toward a sphere and fits it in, from where the view
    /// is headed.
    fn frame_view(&mut self, (center, radius): (Vec3, f64)) {
        let mut to = self.view_animation.map_or(self.camera, |(_, to, _)| to);
        to.frame(center, radius, self.viewport_aspect());
        self.set_view(to);
    }

    fn run(&mut self, event_loop: &ActiveEventLoop, action: Action) {
        match action {
            Action::FrameAll => self.frame_view(self.doc.framed()),
            Action::View(view) => {
                let mut to = self.view_animation.map_or(self.camera, |(_, to, _)| to);
                to.look(view);
                self.set_view(to);
            }
            Action::ToggleOrthographic => {
                self.view_animation = None;
                self.camera.orthographic = !self.camera.orthographic;
                self.redraw.mark(RedrawFlags::CAMERA);
            }
            Action::ToggleFullscreen => {
                if let Some(window) = &self.window {
                    let fullscreen = match window.fullscreen() {
                        Some(_) => None,
                        None => Some(Fullscreen::Borderless(None)),
                    };
                    window.set_fullscreen(fullscreen);
                }
            }
            Action::TogglePanel => ui::toggle_panel(&mut self.ui),
            Action::CancelModal => self.end_modal(event_loop, true),
            Action::Undo | Action::Redo => {
                let before = self.doc.mark();
                let done = match action {
                    Action::Undo => self.doc.undo(),
                    _ => self.doc.redo(),
                };
                if done {
                    self.set_last_op(None);
                    self.document_changed(before);
                }
            }
            Action::CancelWork if self.placing_hole => self.stop_hole(),
            Action::CancelWork => self.cancel_work(Instant::now()),
            Action::AddMenu => self.open_menu(ui::add_menu()),
            Action::Search => self.open_search(),
            Action::Hole if self.placing_hole => self.stop_hole(),
            Action::Hole => self.start_hole(),
            Action::Import => {
                let request = FileRequest {
                    title: "Import a mesh".into(),
                    directory: self.files.folder().to_owned(),
                    extensions: &io::EXTENSIONS,
                    name: String::new(),
                    save: false,
                };
                self.ui.open_file_dialog(request, ui::IMPORT);
            }
            Action::Export => {
                let ids = self.export_ids();
                let Some(&first) = ids.first() else {
                    self.notice = Some("Nothing to export".into());
                    return;
                };
                let request = FileRequest {
                    title: "Export as STL".into(),
                    directory: self.files.folder().to_owned(),
                    extensions: &["stl"],
                    name: self.export_name(first),
                    save: true,
                };
                self.ui.open_file_dialog(request, ui::EXPORT);
            }
            Action::Open => self.ask_unsaved(event_loop, Proceed::Open),
            Action::Save if let Some(path) = self.project.clone() => self.save(path),
            Action::Save | Action::SaveAs => {
                let name = self.project.as_deref().and_then(Path::file_name);
                let request = FileRequest {
                    title: "Save the project".into(),
                    directory: self.files.folder().to_owned(),
                    extensions: &[project::EXTENSION],
                    name: name.map_or(format!("model.{}", project::EXTENSION), |n| n.to_string_lossy().into_owned()),
                    save: true,
                };
                self.ui.open_file_dialog(request, ui::SAVE);
            }
            Action::PickMode(mode) => {
                let mode = if self.selection.mode() == mode {
                    PickMode::Mixed
                } else {
                    mode
                };
                self.selection.set_mode(mode);
                // The highlight and the pick both follow the mode.
                self.redraw.mark(RedrawFlags::SELECTION);
                self.refresh_hover();
            }
            Action::SelectAll => {
                if self
                    .selection
                    .replace(select_all(&self.doc, &self.derived, self.selection.mode()))
                {
                    self.redraw.mark(RedrawFlags::SELECTION);
                }
            }
            Action::SelectNone => {
                if self.selection.clear() {
                    self.redraw.mark(RedrawFlags::SELECTION);
                }
            }
            Action::BoxSelect => {
                self.ui.clear_hover();
                self.hover_viewport(None);
                self.modal = Some(Modal::BoxSelect { start: None });
            }
            Action::DeleteSelected if self.sketching.is_some() => self.sketch_delete(),
            Action::DeleteSelected => {
                let bodies = self.selection.bodies();
                if !bodies.is_empty() {
                    self.commit(self.doc.removal(&bodies));
                }
            }
            Action::Boolean(op) => self.combine(op),
            Action::FrameSelected => {
                if let Some((center, radius)) = self.selection.bounds(&self.doc, &self.derived) {
                    let mut to = self.view_animation.map_or(self.camera, |(_, to, _)| to);
                    to.frame(center, radius, self.viewport_aspect());
                    self.set_view(to);
                }
            }
            Action::Transform(tool) => match &mut self.modal {
                Some(Modal::Transform { tool: running, .. }) => {
                    running.set_tool(tool);
                    self.update_transform();
                }
                _ => self.start_transform(event_loop, tool, None),
            },
            Action::Constrain { axis, plane } => {
                if let Some(Modal::Transform { tool, .. }) = &mut self.modal {
                    tool.constrain(axis, plane);
                    self.update_transform();
                }
            }
            Action::ConfirmModal => self.end_modal(event_loop, false),
            Action::Duplicate => self.duplicate(event_loop),
            Action::ToggleSketch => self.toggle_sketch(),
            Action::SketchTool(tool) => self.sketch_tool(Some(tool)),
            Action::SelectTool => self.sketch_tool(None),
            Action::ConstraintTool(kind) => self.sketch_constraint_tool(kind),
            Action::SketchBack => self.sketch_back(),
            Action::Dimension => self.sketch_dimension(),
            Action::ConstrainMenu => self.sketch_constrain_menu(),
        }
    }

    /// Starts `tool` on the selected bodies at the cursor. A drag on a gizmo
    /// `handle` starts it constrained to the handle's axis, and its release
    /// confirms.
    fn start_transform(
        &mut self,
        event_loop: &ActiveEventLoop,
        tool: Tool,
        handle: Option<Handle>,
    ) {
        let mut start: Vec<(FeatureId, Transform)> =
            self.selected_solids().into_iter().filter_map(|id| self.doc.placement(id)).collect();
        start.sort_unstable_by_key(|&(id, _)| id);
        start.dedup_by_key(|&mut (id, _)| id);
        let (Some((pivot, _)), Some(viewport)) = (
            self.selection.bounds(&self.doc, &self.derived),
            self.renderer.as_ref().and_then(Renderer::viewport),
        ) else {
            return;
        };
        if start.is_empty() {
            return;
        }
        let frame = (self.active_solid().and_then(|id| self.doc.placement(id)))
            .map_or(Quat::IDENTITY, |(_, placement)| placement.rotation);
        if let Some((_, to, _)) = self.view_animation.take() {
            self.camera = to;
            self.redraw.mark(RedrawFlags::CAMERA);
        }
        self.ui.clear_hover();
        self.hover_viewport(None);
        let cursor = [self.cursor.x, self.cursor.y];
        let mut transform =
            TransformTool::new(tool, start, pivot, frame, self.camera, viewport, cursor);
        if let Some(handle) = handle {
            transform.drag = true;
            match handle {
                Handle::X => transform.constrain(0, false),
                Handle::Y => transform.constrain(1, false),
                Handle::Z => transform.constrain(2, false),
                Handle::Center => {}
            }
        }
        let Some(window) = &self.window else {
            return;
        };
        self.modal = Some(Modal::Transform {
            tool: Box::new(transform),
            grab: PointerGrab::start(window, event_loop, self.cursor),
        });
        self.update_transform();
    }

    /// Previews the running transform for the current input.
    fn update_transform(&mut self) {
        let keys = self.tool_keys();
        let Some(Modal::Transform { tool, .. }) = &mut self.modal else {
            return;
        };
        tool.update(keys, self.display.unit, self.ui.scale_factor);
        self.doc.preview(tool.command());
        if self.update_derived(self.doc.mark()) {
            self.redraw.mark(RedrawFlags::GEOMETRY);
        }
        self.redraw
            .mark(RedrawFlags::TRANSFORMS | RedrawFlags::OVERLAY);
    }

    /// Copies the selected bodies as one undo step, selects the copies, with
    /// the same elements, and starts moving them.
    fn duplicate(&mut self, event_loop: &ActiveEventLoop) {
        let (copies, of) = self.doc.copies(&self.selection.bodies());
        if copies.is_empty() {
            return;
        }
        let copy_of = |id: BodyId| of.get(&id).copied();
        let items: Vec<Selected> = self
            .selection
            .items()
            .iter()
            .filter_map(|item| match *item {
                Selected::Body(id) => Some(Selected::Body(copy_of(id)?)),
                Selected::Element(id, element) => Some(Selected::Element(copy_of(id)?, element)),
                Selected::Region(..) | Selected::Plane(_) => None,
            })
            .collect();
        self.commit(self.doc.adding(copies));
        self.selection.replace(items);
        self.redraw.mark(RedrawFlags::SELECTION);
        self.start_transform(event_loop, Tool::Move, None);
    }

    /// A boolean of the two selected bodies, the active one first: what
    /// the other adds to it, takes from it, or shares with it. The result
    /// becomes the selection.
    fn combine(&mut self, op: Op) {
        let bodies = self.selection.bodies();
        let (Some(target), &[a, b]) = (self.active_body(), &bodies[..]) else {
            return;
        };
        let tool = if a == target { b } else { a };
        let Some(feature) = self.doc.combine(op, [target, tool]) else {
            return;
        };
        if self.commit(self.doc.adding(vec![feature])) {
            self.selection.replace([Selected::Body(target)]);
            self.redraw.mark(RedrawFlags::SELECTION);
        }
    }

    /// Starts the camera drag the modifiers choose.
    fn start_camera_drag(&mut self, event_loop: &ActiveEventLoop) {
        let drag = if self.modifiers.shift_key() {
            CameraDrag::Pan
        } else if self.modifiers.control_key() {
            CameraDrag::Zoom
        } else {
            let selected = self.selection.bounds(&self.doc, &self.derived);
            CameraDrag::Orbit {
                pivot: selected.map_or(self.camera.target, |(center, _)| center),
            }
        };
        self.view_animation = None;
        self.ui.clear_hover();
        self.hover_viewport(None);
        let Some(window) = &self.window else {
            return;
        };
        self.modal = Some(Modal::Camera {
            drag,
            camera: self.camera,
            grab: PointerGrab::start(window, event_loop, self.cursor),
        });
    }

    /// Moves the view to `to`, animated unless the display says otherwise.
    /// Input that moves the camera itself ends the animation where it is.
    fn set_view(&mut self, to: OrbitCamera) {
        self.view_animation = None;
        match self.display.animate {
            true => self.view_animation = Some((self.camera, to, Instant::now())),
            false => self.camera = to,
        }
        self.redraw.mark(RedrawFlags::CAMERA);
    }

    /// Moves a running view animation to `now`.
    fn animate_view(&mut self, now: Instant) {
        let Some((from, to, start)) = self.view_animation else {
            return;
        };
        let t = (now - start).as_secs_f64() / VIEW_ANIMATION.as_secs_f64();
        self.camera = from.blend(&to, t);
        if t >= 1.0 {
            self.view_animation = None;
        }
        self.redraw.mark(RedrawFlags::CAMERA);
    }

    /// The viewport's aspect ratio as last drawn; 1 before the first frame.
    /// Where the grid lies: in the sketch's plane while sketching, else in
    /// the origin plane a straight view of a side faces, else on the floor.
    fn grid_frame(&self) -> Transform {
        if let Some(mode) = &self.sketching {
            return mode.frame;
        }
        let forward = self.camera.forward();
        let faced = (OriginPlane::ALL.into_iter()).find(|plane| plane.frame().rotation.rotate(Vec3::Z).dot(forward).abs() > 1.0 - 1e-9);
        faced.unwrap_or(OriginPlane::Top).frame()
    }

    fn viewport_aspect(&self) -> f64 {
        let viewport = self.renderer.as_ref().and_then(Renderer::viewport);
        viewport.map_or(1.0, |v| v.extent.width as f64 / v.extent.height as f64)
    }

    /// Ends the running modal; `cancel` undoes what it did.
    fn end_modal(&mut self, event_loop: &ActiveEventLoop, cancel: bool) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        if let (Some(window), Some(grab)) = (&self.window, modal.grab()) {
            grab.end(window, event_loop);
            self.cursor = grab.origin;
        }
        match modal {
            Modal::Camera { camera, .. } if cancel => {
                self.camera = camera;
                self.redraw.mark(RedrawFlags::CAMERA);
            }
            Modal::Camera { .. } => {}
            Modal::BoxSelect { start } => {
                if start.is_some() {
                    self.redraw.mark(RedrawFlags::OVERLAY);
                }
            }
            Modal::Transform { .. } if cancel => {
                self.doc.cancel();
                self.redraw
                    .mark(RedrawFlags::TRANSFORMS | RedrawFlags::OVERLAY);
            }
            Modal::Transform { tool, .. } => {
                let op = LastOp::Transform {
                    start: tool.start().to_vec(),
                    pivot: tool.pivot,
                    space: tool.space(),
                    value: tool.value,
                };
                if self.commit(tool.command()) {
                    self.set_last_op(Some(op));
                }
            }
        }
        // No hover test ran meanwhile.
        self.pointer_moved();
    }

    /// Input while a modal runs. The UI gets none of it.
    fn modal_event(&mut self, event_loop: &ActiveEventLoop, event: &WindowEvent) {
        if let WindowEvent::KeyboardInput { event, .. } = event {
            if !self.type_into_tool(event) {
                self.shortcut(event_loop, event);
            }
            return;
        }
        let pressed = |button, state| match event {
            WindowEvent::MouseInput {
                state: s,
                button: b,
                ..
            } => *b == button && *s == state,
            _ => false,
        };
        match &mut self.modal {
            Some(Modal::Camera { .. }) => {
                if pressed(MouseButton::Middle, ElementState::Released) {
                    self.end_modal(event_loop, false);
                }
            }
            Some(Modal::BoxSelect { start }) => {
                if let WindowEvent::CursorMoved { position, .. } = event {
                    self.cursor = *position;
                    if start.is_some() {
                        self.redraw.mark(RedrawFlags::OVERLAY);
                    }
                } else if pressed(MouseButton::Left, ElementState::Pressed) {
                    *start = Some(self.cursor);
                    self.redraw.mark(RedrawFlags::OVERLAY);
                } else if pressed(MouseButton::Left, ElementState::Released) && start.is_some() {
                    self.finish_box_select(event_loop);
                } else if pressed(MouseButton::Right, ElementState::Pressed) {
                    self.end_modal(event_loop, true);
                }
            }
            Some(Modal::Transform { tool, .. }) => {
                // A drag from a gizmo handle ends with its release.
                let confirm = match tool.drag {
                    true => ElementState::Released,
                    false => ElementState::Pressed,
                };
                if pressed(MouseButton::Left, confirm) {
                    self.end_modal(event_loop, false);
                } else if pressed(MouseButton::Right, ElementState::Pressed) {
                    self.end_modal(event_loop, true);
                }
            }
            None => {}
        }
    }

    /// Types a key into a running transform's value: digits, a decimal
    /// point or comma, a minus, and Backspace. Returns whether it was taken;
    /// what is not goes to the shortcuts.
    fn type_into_tool(&mut self, key: &KeyEvent) -> bool {
        let Some(Modal::Transform { tool, .. }) = &mut self.modal else {
            return false;
        };
        let typed = match &key.logical_key {
            Key::Named(NamedKey::Backspace) => None,
            Key::Character(text) => match text.chars().collect::<Vec<_>>()[..] {
                [c] if transform::TYPED.contains(c) => Some(c),
                _ => return false,
            },
            _ => return false,
        };
        if key.state == ElementState::Pressed {
            match typed {
                Some(c) => tool.type_char(c),
                None => tool.backspace(),
            }
            self.update_transform();
        }
        true
    }

    /// The modifiers as a running transform reads them.
    fn tool_keys(&self) -> Keys {
        Keys {
            snap: self.modifiers.control_key(),
            fine: self.modifiers.shift_key(),
        }
    }
}

fn earliest(a: Option<Instant>, b: Option<Instant>) -> Option<Instant> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

fn is_input(event: &WindowEvent) -> bool {
    matches!(
        event,
        WindowEvent::CursorMoved { .. }
            | WindowEvent::CursorEntered { .. }
            | WindowEvent::CursorLeft { .. }
            | WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::KeyboardInput { .. }
            | WindowEvent::Ime(_)
            | WindowEvent::Touch(_)
    )
}

impl ApplicationHandler<AppEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let size = PhysicalSize::new(1600, 1000);
        let mut attributes = Window::default_attributes()
            .with_title("cad")
            .with_inner_size(size)
            .with_theme(Some(Theme::Dark))
            // Shown after the renderer exists, so Windows never shows a white
            // window, and never on another monitor first.
            .with_visible(false)
            .with_active(!self.placement.background);
        if let Some(index) = self.placement.monitor {
            match event_loop.available_monitors().nth(index) {
                Some(monitor) => {
                    let (at, room) = (monitor.position(), monitor.size());
                    let centre =
                        |at: i32, room: u32, size: u32| at + (room as i32 - size as i32) / 2;
                    attributes = attributes.with_position(PhysicalPosition::new(
                        centre(at.x, room.width, size.width),
                        centre(at.y, room.height, size.height),
                    ));
                }
                None => {
                    let names: Vec<String> = event_loop
                        .available_monitors()
                        .enumerate()
                        .map(|(i, m)| format!("{i}: {}", m.name().unwrap_or_default()))
                        .collect();
                    eprintln!("cad: no monitor {index}; there are {}", names.join(", "));
                    std::process::exit(2);
                }
            }
        }
        let window = event_loop.create_window(attributes).unwrap();
        self.caption = WindowCaption::install(&window);
        if self.caption.is_some() {
            ui::show_title_bar(&mut self.ui);
        }
        // Raw motion is only read during a pointer grab; otherwise every mouse
        // move anywhere on the desktop would wake the loop.
        event_loop.listen_device_events(DeviceEvents::Never);

        self.renderer = Some(Renderer::create(&window, &self.font.images[0]));
        self.redraw.mark(RedrawFlags::GEOMETRY);
        self.ui.set_scale_factor(window.scale_factor() as f32);
        self.size = window.inner_size();
        self.ui.resize(self.size.into());

        window.set_visible(true);
        self.window = Some(window);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let Some(bench) = &mut self.bench
            && is_input(&event)
        {
            return bench.ignore_input();
        }
        self.window_input(event_loop, event);
    }

    fn user_event(&mut self, _: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::GeometryReady => self.geometry_ready(),
            AppEvent::FilesReady => self.files_waiting = true,
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let Some(bench) = &mut self.bench {
            return bench.ignore_input();
        }
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event {
            self.mouse_motion(dx, dy);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.stats.wakeup();
        let now = Instant::now();
        if let Some(mut bench) = self.bench.take() {
            bench.step(self, event_loop, now);
            self.bench = Some(bench);
        }
        self.flush_move();
        self.handle_ui_events(event_loop);
        if self.files_waiting && !self.doc.previewing() {
            self.files_waiting = false;
            self.files_ready(event_loop);
        }
        // What waited for a save goes when nothing asks or saves any more:
        // its menu or dialog was closed without an answer.
        if self.proceed.is_some() && !self.ui.menu_open() && !self.ui.dialog_open() && !self.files.saving() {
            self.proceed = None;
        }
        if self.doc.modified() != self.title_modified {
            self.show_title();
        }
        self.animate_view(now);
        self.sync_ui_grab(event_loop);
        // Once the scene stopped moving under the cursor, not for every frame
        // of a move.
        if self.hover_stale && self.modal.is_none() && !self.redraw.pending(SCENE_MOVED) {
            self.refresh_hover();
        }
        if !self.bench.as_ref().is_some_and(Bench::takes_picks) {
            self.apply_pick();
        }
        // The document or the selection changed since the last frame.
        let changed = RedrawFlags::GEOMETRY | RedrawFlags::TRANSFORMS | RedrawFlags::SELECTION;
        if self.redraw.pending(changed) {
            self.show_properties();
        }
        self.refresh_toolbar();
        let handle = self.renderer.as_ref().and_then(Renderer::gizmo_hovered);
        let hover = self.hover_target().and_then(|item| Hovered::of(&self.doc, item));
        let failed = self.derived.failed().then_some("A boolean could not be computed");
        let background = Background {
            file: self.files.running(),
            computing: self.derived.running_since(),
            notice: self.notice.as_deref().or(failed),
        };
        self.status.update(
            &mut self.ui,
            self.modal.as_ref(),
            self.placing_hole,
            self.sketching.as_ref(),
            handle,
            hover,
            &self.selection,
            &self.display,
            &background,
            now,
        );
        let status_deadline = status::deadline(&background, now);
        // After input and after a frame's layout, both of which can move the
        // hover. A hover alone dirties nothing, so this cannot wait for `draw`.
        if let Some(window) = &self.window {
            self.ui.apply_cursor(window);
        }

        self.collect_shown();
        let bench_deadline = self.bench.as_ref().and_then(Bench::deadline);
        let (needs_frame, mut deadline) = self.redraw.before_wait(&mut self.ui, now);
        deadline = earliest(deadline, bench_deadline);
        deadline = earliest(deadline, status_deadline);
        if let Some(renderer) = &mut self.renderer {
            deadline = earliest(deadline, renderer.poll_deadline(now));
            deadline = earliest(deadline, renderer.pick_deadline(now));
        }

        // A minimized window presents nothing, so asking would only spin.
        let visible = self.size.width > 0 && self.size.height > 0;
        if needs_frame
            && visible
            && let Some(window) = &self.window
            && let Some(renderer) = &mut self.renderer
        {
            // The frame waits for its start; input keeps arriving meanwhile.
            match renderer.next_frame_start(now) {
                Some(start) if start <= now => window.request_redraw(),
                start => deadline = earliest(deadline, start),
            }
        }
        event_loop.set_control_flow(match deadline {
            // winit looks at an exit only after its next wait.
            _ if event_loop.exiting() => ControlFlow::Poll,
            Some(deadline) => ControlFlow::WaitUntil(deadline),
            None => ControlFlow::Wait,
        });
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        println!("{}", self.stats.summary());
        if let Some(renderer) = &mut self.renderer {
            renderer.destroy();
        }
    }
}

impl App {
    /// The budget run, once the event loop has ended.
    pub fn into_bench(self) -> Option<Bench> {
        self.bench
    }

    /// A window event, real or from the budget run.
    fn window_input(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        match &event {
            WindowEvent::RedrawRequested => return self.draw(),
            WindowEvent::Resized(size) => {
                self.size = *size;
                if let Some(window) = &self.window {
                    ui::show_maximized(&mut self.ui, window.is_maximized());
                }
                self.redraw.mark(RedrawFlags::SURFACE);
                return;
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.ui.set_scale_factor(*scale_factor as f32);
                // The overlay is drawn at the new scale too; the size follows in `Resized`.
                self.redraw.mark(RedrawFlags::UI | RedrawFlags::OVERLAY);
                return;
            }
            WindowEvent::CloseRequested => return self.ask_unsaved(event_loop, Proceed::Exit),
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
                // Ctrl snaps at once, without waiting for motion.
                self.update_transform();
            }
            WindowEvent::Focused(false) => {
                self.end_modal(event_loop, true);
                self.cancel_sketch_drag();
                self.ui.cancel_capture();
            }
            WindowEvent::DroppedFile(path) if project::is_project(path) => {
                return self.ask_unsaved(event_loop, Proceed::OpenFile(path.clone()));
            }
            WindowEvent::DroppedFile(path) => return self.files.import(path.clone()),
            _ => {}
        }

        if self.modal.is_some() && is_input(&event) {
            return self.modal_event(event_loop, &event);
        }
        if let WindowEvent::CursorMoved { position, .. } = event {
            self.cursor = position;
            self.pending_move = true;
            return;
        }
        // Everything else sees the UI hover at the latest cursor position.
        self.flush_move();

        let Some(window) = &self.window else {
            return;
        };
        let used = self.ui.window_event(&event, window).is_new();
        if let WindowEvent::KeyboardInput { event: key, .. } = &event {
            if !used && !self.type_into_sketch(key) {
                self.shortcut(event_loop, key);
            }
            return;
        }

        if let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Middle,
            ..
        } = event
            && self.ui.hovered_canvas() == Some(VIEWPORT_CANVAS)
        {
            self.start_camera_drag(event_loop);
        }
        if let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Left,
            ..
        } = event
            && self.ui.hovered_canvas() == Some(VIEWPORT_CANVAS)
        {
            match self.renderer.as_ref().and_then(Renderer::gizmo_hovered) {
                _ if self.sketching.is_some() => self.sketch_press(self.modifiers.shift_key()),
                Some(handle) => self.start_transform(event_loop, Tool::Move, Some(handle)),
                None => self.click(Click {
                    toggle: self.modifiers.shift_key(),
                    chain: self.modifiers.alt_key(),
                }),
            }
        }
        if let WindowEvent::MouseInput {
            state: ElementState::Released,
            button: MouseButton::Left,
            ..
        } = event
        {
            self.sketch_release();
        }
        if let WindowEvent::MouseWheel { delta, .. } = event
            && !used
            && self.ui.hovered_canvas() == Some(VIEWPORT_CANVAS)
        {
            let notches = match delta {
                MouseScrollDelta::LineDelta(_, y) => y as f64,
                MouseScrollDelta::PixelDelta(position) => position.y / PIXELS_PER_NOTCH,
            };
            // Toward what is under the cursor, else along its ray.
            let pixel = [self.cursor.x, self.cursor.y];
            let viewport = self.renderer.as_ref().and_then(Renderer::viewport);
            let point = self
                .hover
                .map(|hit| hit.point)
                .or_else(|| self.camera.point_at_target_depth(viewport?, pixel));
            self.view_animation = None;
            self.camera
                .zoom_at(notches, point.unwrap_or(self.camera.target));
            self.redraw.mark(RedrawFlags::CAMERA);
        }
        if let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Right,
            ..
        } = event
            && self.ui.hovered_canvas() == Some(VIEWPORT_CANVAS)
        {
            let panel = ui::panel_shown(&mut self.ui);
            let entries = ui::context_menu(
                &self.doc,
                &self.selection,
                &self.camera,
                panel,
            );
            self.open_menu(entries);
        }
    }

    /// Opens one of the app's menus at the cursor; its items come back in `menu_chosen`.
    fn open_menu(&mut self, entries: Vec<MenuEntry>) {
        let at = Vec2::new(self.cursor.x as f32, self.cursor.y as f32);
        self.ui.open_menu(entries, at, ui::MENU);
    }

    /// A pie of `entries` around the cursor, its items chosen as a menu's.
    fn open_pie(&mut self, entries: Vec<MenuEntry>) {
        let at = Vec2::new(self.cursor.x as f32, self.cursor.y as f32);
        self.ui.open_pie(entries, at, ui::MENU);
    }

    /// Raw pointer motion, real or from the budget run.
    fn mouse_motion(&mut self, dx: f64, dy: f64) {
        if let Some(Modal::Camera { drag, .. }) = self.modal {
            match drag {
                CameraDrag::Orbit { pivot } => self.camera.orbit_around(dx, dy, pivot),
                CameraDrag::Pan => {
                    let viewport = self.renderer.as_ref().and_then(Renderer::viewport);
                    let height = viewport.map_or(1, |v| v.extent.height);
                    self.camera.pan(dx, dy, height);
                }
                CameraDrag::Zoom => self.camera.zoom(-dy / PIXELS_PER_NOTCH),
            }
            self.redraw.mark(RedrawFlags::CAMERA);
        } else if let Some(Modal::Transform { .. }) = self.modal {
            let keys = self.tool_keys();
            if let Some(Modal::Transform { tool, .. }) = &mut self.modal {
                tool.motion(dx, dy, keys);
            }
            self.update_transform();
        } else if self.ui_grab.is_some() {
            self.ui.pointer_motion(dx, dy);
        }
    }
}

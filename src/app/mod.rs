//! The application: the winit event loop and everything that reacts to it.
//!
//! Where events come from, and where they go:
//! - Window events (`window_event`): input is routed in `input.rs`, in one
//!   order: a running modal, then the UI, then the shortcuts or the viewport.
//! - Raw pointer motion (`device_event`), only during a pointer grab: to the
//!   running modal or the UI drag (`modal.rs`).
//! - Worker threads (`user_event`, an `AppEvent`): derived meshes
//!   (`document.rs`) and files (`project.rs`).
//! - The UI's own event queue, drained in `about_to_wait` (`ui_events.rs`):
//!   buttons, fields, menus, dialogs. Keys, buttons, menu items and the
//!   search all run an `Action` through `App::run` (`commands.rs`).
//!
//! Handlers never draw: they change state and mark what is dirty in
//! `Redraw`. `about_to_wait` then asks for a frame when something is, and
//! `RedrawRequested` draws it (`frame.rs`); otherwise the loop sleeps until
//! the next event or deadline.
//!
//! The rest is one file per concern, each an `impl App` block beside the
//! state it owns: the camera (`view.rs`), what the pointer is over
//! (`hover.rs`), what a click selects (`selecting.rs`), document changes
//! (`document.rs`), modelling commands (`modeling.rs`), `G`/`R`/`S`
//! (`transform.rs`), sketch mode (`sketching`), the field panels
//! (`properties.rs`) and the status line (`status.rs`).

mod alloc_count;
pub(crate) mod bench;
pub(crate) mod commands;
mod document;
pub(crate) mod extrude;
pub(crate) mod feature_list;
pub(crate) mod files;
mod frame;
mod frame_stats;
mod hover;
mod input;
mod jobs;
mod modal;
mod modeling;
mod project;
pub(crate) mod properties;
pub(crate) mod pull;
mod redraw;
mod selecting;
pub(crate) mod shortcuts;
pub(crate) mod sketching;
mod status;
pub(crate) mod revolve;
pub(crate) mod sweep;
pub(crate) mod tool_input;
pub(crate) mod waiting;
pub(crate) mod transform;
mod ui_events;
mod view;

use std::time::Instant;

use iron_oxide::ui::{ArteryFont, Ui, WindowCaption};
use winit::{
    application::ApplicationHandler,
    dpi::{PhysicalPosition, PhysicalSize},
    event::{DeviceEvent, DeviceId, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, DeviceEvents, EventLoopProxy},
    keyboard::ModifiersState,
    window::{Theme, Window, WindowId},
};

use crate::{
    doc::{Derived, Document, Mark, Selection},
    render::{Display, OrbitCamera, Renderer},
    sketch::Constraint,
    ui,
};
pub use bench::Bench;
use commands::CommandBar;
use files::Files;
use frame_stats::FrameStats;
use hover::Hover;
use modal::{Modal, PointerGrab};
use project::Project;
use properties::Panels;
use redraw::{Redraw, RedrawFlags};
use shortcuts::Shortcuts;
use status::{Background, Hovered, StatusLine};
use view::View;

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

/// Where and how the window opens, from the command line.
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowPlacement {
    /// The monitor it opens on, centred, by its index in winit's list.
    pub monitor: Option<usize>,
    /// Opens without taking the focus, so a test run leaves the app in use alone.
    pub background: bool,
}

pub struct App {
    // The model.
    doc: Document,
    /// The meshes of the document's booleans.
    derived: Derived,
    /// While `derived` computes: where the history was before the change
    /// that made it start, which cancelling the computation restores.
    computing_from: Option<Mark>,
    selection: Selection,
    project: Project,
    /// What the last background work left to say, until the document
    /// changes again.
    notice: Option<String>,

    // The window and what draws into it.
    window: Option<Window>,
    /// The UI's title bar in place of the system caption, where the platform allows it.
    caption: Option<WindowCaption>,
    renderer: Option<Renderer>,
    font: ArteryFont<'static>,
    /// The latest size from `Resized`, applied on the next frame.
    size: PhysicalSize<u32>,
    redraw: Redraw,
    stats: FrameStats,

    // Input.
    cursor: PhysicalPosition<f64>,
    /// `cursor` moved since the UI last saw it. Moves are coalesced: the UI
    /// hit-tests once per batch of events, not once per `CursorMoved`.
    pending_move: bool,
    modifiers: ModifiersState,
    shortcuts: Shortcuts,
    modal: Option<Modal>,
    /// Held while a UI drag asks for a pointer lock.
    ui_grab: Option<PointerGrab>,

    // The viewport.
    view: View,
    display: Display,
    hover: Hover,
    /// What waits for clicks in the viewport, if anything: the Hole tool's
    /// face, the adjust panel's regions or axis.
    waiting: Option<waiting::Waiting>,
    /// The sketch being edited; the viewport's pointer and keys go to it.
    sketching: Option<sketching::SketchMode>,
    /// The constraints the open constrain menu offers, by its item ids.
    sketch_offered: Vec<Constraint>,
    /// Where the gizmo stands: the selection's centre; none without a selection.
    gizmo_at: Option<crate::math::Vec3>,
    /// A running transform's value as the overlay shows it, reused.
    tool_value: String,

    // The panels.
    ui: Ui,
    panels: Panels,
    commands: CommandBar,
    status: StatusLine,

    /// The budget run, while `cad --bench` runs. Real input is ignored then.
    bench: Option<Bench>,
    placement: WindowPlacement,
}

impl App {
    pub fn new(bench: Option<Bench>, placement: WindowPlacement, proxy: EventLoopProxy<AppEvent>) -> Self {
        let font = ArteryFont::parse(FONT).expect("font/harness.arfont");
        let combined = font.combined(&[FONT_NAME, ICON_FONT]);
        let mut ui = Ui::create(
            true,
            combined.unwrap_or_else(|| panic!("no {FONT_NAME:?} or {ICON_FONT:?} in the atlas")),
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
        ui::show_features(&mut ui, feature_list::feature_rows(&doc, &derived));

        Self {
            doc,
            derived,
            computing_from: None,
            selection: Selection::default(),
            project: Project::new(files),
            notice: None,
            window: None,
            caption: None,
            renderer: None,
            font,
            size: PhysicalSize::default(),
            redraw: Redraw::default(),
            stats: FrameStats::default(),
            cursor: PhysicalPosition::default(),
            pending_move: false,
            modifiers: ModifiersState::empty(),
            shortcuts: Shortcuts::default(),
            modal: None,
            ui_grab: None,
            view: View::new(camera),
            display,
            hover: Hover::default(),
            waiting: None,
            sketching: None,
            sketch_offered: Vec::new(),
            gizmo_at: None,
            tool_value: String::new(),
            ui,
            panels: Panels::new(),
            commands: CommandBar::default(),
            status: StatusLine::default(),
            bench,
            placement,
        }
    }

    /// The budget run, once the event loop has ended.
    pub fn into_bench(self) -> Option<Bench> {
        self.bench
    }

    /// Creates the window on the monitor the command line names.
    fn create_window(&mut self, event_loop: &ActiveEventLoop) -> Window {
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
            let Some(monitor) = event_loop.available_monitors().nth(index) else {
                let names: Vec<String> = (event_loop.available_monitors().enumerate())
                    .map(|(i, m)| format!("{i}: {}", m.name().unwrap_or_default()))
                    .collect();
                eprintln!("cad: no monitor {index}; there are {}", names.join(", "));
                std::process::exit(2);
            };
            let (at, room) = (monitor.position(), monitor.size());
            let centre = |at: i32, room: u32, size: u32| at + (room as i32 - size as i32) / 2;
            attributes = attributes.with_position(PhysicalPosition::new(
                centre(at.x, room.width, size.width),
                centre(at.y, room.height, size.height),
            ));
        }
        event_loop.create_window(attributes).unwrap()
    }

    /// Brings what depends on the state up to date after the wakeup's
    /// events: the hover, the panels, the toolbar and the status line.
    /// Returns when the status line wants to change again.
    fn after_events(&mut self, event_loop: &ActiveEventLoop, now: Instant) -> Option<Instant> {
        self.animate_view(now);
        self.sync_ui_grab(event_loop);
        // Once the scene stopped moving under the cursor, not for every frame
        // of a move.
        if self.hover.stale && self.modal.is_none() && !self.redraw.pending(frame::SCENE_MOVED) {
            self.refresh_hover();
        }
        if !self.bench.as_ref().is_some_and(Bench::takes_picks) {
            self.apply_pick();
        }
        // The document or the selection changed since the last frame.
        if self.redraw.pending(RedrawFlags::GEOMETRY | RedrawFlags::TRANSFORMS | RedrawFlags::SELECTION) {
            self.show_properties();
        }
        self.refresh_toolbar();
        let handle = self.renderer.as_ref().and_then(Renderer::gizmo_hovered);
        let hover = self.hover_target().and_then(|item| Hovered::of(&self.doc, item));
        let failed = self.derived.failed().then_some("A boolean could not be computed");
        let background = Background {
            file: self.project.files.running(),
            computing: self.derived.running_since(),
            notice: self.notice.as_deref().or(failed),
        };
        self.status.update(
            &mut self.ui,
            self.modal.as_ref(),
            self.waiting.as_ref(),
            self.sketching.as_ref(),
            handle,
            hover,
            &self.selection,
            &self.display,
            &background,
            now,
        );
        status::deadline(&background, now)
    }

    /// Asks for a frame when something is dirty and its start has come,
    /// else sleeps until the earliest deadline.
    fn schedule(&mut self, event_loop: &ActiveEventLoop, now: Instant, status_deadline: Option<Instant>) {
        let (needs_frame, mut deadline) = self.redraw.before_wait(&mut self.ui, now);
        deadline = earliest(deadline, self.bench.as_ref().and_then(Bench::deadline));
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
}

fn earliest(a: Option<Instant>, b: Option<Instant>) -> Option<Instant> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

impl ApplicationHandler<AppEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let window = self.create_window(event_loop);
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
            && input::is_input(&event)
        {
            return bench.ignore_input();
        }
        self.window_input(event_loop, event);
    }

    fn user_event(&mut self, _: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::GeometryReady => self.geometry_ready(),
            AppEvent::FilesReady => self.project.results_waiting = true,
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

    /// After each batch of events: the UI's queue, the files, then what
    /// follows from the state, then the wait.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.stats.wakeup();
        let now = Instant::now();
        if let Some(mut bench) = self.bench.take() {
            bench.step(self, event_loop, now);
            self.bench = Some(bench);
        }
        self.flush_move();
        self.handle_ui_events(event_loop);
        self.follow_project(event_loop);
        let status_deadline = self.after_events(event_loop, now);
        // After input and after a frame's layout, both of which can move the
        // hover. A hover alone dirties nothing, so this cannot wait for `draw`.
        if let Some(window) = &self.window {
            self.ui.apply_cursor(window);
        }
        self.collect_shown();
        self.schedule(event_loop, now, status_deadline);
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        println!("{}", self.stats.summary());
        if let Some(renderer) = &mut self.renderer {
            renderer.destroy();
        }
    }
}

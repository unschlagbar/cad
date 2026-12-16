//! `cad --bench`: the budget run (`PLAN_EN.md` Section 2). The app runs
//! scripted scenarios, feeding synthetic input through the same handlers as
//! real input, measures every budget, prints them, appends them to
//! `bench/history.csv` and exits non-zero when one is broken. Real input is
//! ignored while it runs; keys are driven through their actions, because a
//! `KeyEvent` cannot be built outside winit.
//!
//! The scenarios, in order: launch until the first frame is on screen, a
//! second to settle, 5 s idle, a 2 s orbit with raw motion at 1000 Hz, UI
//! frames (a hover sweep over the panel and panel toggles), then the scene:
//! 216 spheres of distinct radii added in one command (about 1M triangles,
//! each sphere its own mesh), a second to settle, a search tree built over
//! the scene's triangles, picks on a grid over the viewport, a box select over the whole viewport, and the same orbit over
//! them, then an import: a binary STL of about 1M triangles dropped
//! on the window, until a frame drew it, and a second to settle. Last come
//! two hole drags, in a box and in an imported mesh of about 100,000
//! triangles: the Hole tool clicked at the viewport's centre, then the
//! diameter dragged through the adjust panel at the rate of raw motion,
//! each result timed from the step that asked for it to the frame that drew
//! it, and after a second to settle an extrude drag: a circle on a box's
//! top face extruded by `E` and raw motion upward, its results timed the
//! same way. Times on screen
//! come from the renderer's [`Shown`] reports, which arrive a frame or more
//! after the frame was drawn.

pub(crate) mod report;
mod system;

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use winit::{
    dpi::PhysicalPosition,
    event::{DeviceId, ElementState, MouseButton, WindowEvent},
    event_loop::ActiveEventLoop,
};

use iron_oxide::ui::ValueChange;

use super::{
    App, files::FACE_ANGLE, frame_stats::FrameSample, properties::LastOp, redraw::RedrawFlags, shortcuts::Action,
};
use crate::{
    doc::{BodyId, Document, FeatureKind, PickMode, Selected, SketchFeature, SketchPlane},
    io::write_stl,
    kernel::{
        Shape,
        bvh::{Aabb, Bvh},
        import::import,
    },
    math::{Transform, Vec3},
    sketch::Sketch,
    render::{GpuTime, OrbitCamera, Renderer, Shown},
    ui::Field,
};
use report::{Limit, Measure, Value};

/// The run gives up when no frame was drawn by then.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(5);
const SETTLE: Duration = Duration::from_secs(1);
const IDLE: Duration = Duration::from_secs(5);
const ORBIT: Duration = Duration::from_secs(2);
/// A 1000 Hz mouse.
const MOTION_INTERVAL: Duration = Duration::from_millis(1);
/// Raw motion per event, in mouse counts.
const ORBIT_MOTION: (f64, f64) = (2.0, 0.0);
const UI_INTERVAL: Duration = Duration::from_millis(50);
const SWEEP_STEPS: u32 = 30;
/// Even, so the panel ends as it started.
const TOGGLES: u32 = 10;
/// The scene: spheres on a cube grid of this many per side.
const GRID: u32 = 6;
const GRID_SPACING: f64 = 0.9 * SCENE_SCALE;
const SPHERE_RADIUS: f64 = 0.27 * SCENE_SCALE;
/// Added to the radius per sphere, so no two share a mesh. Every sphere
/// gets the least segments, 72 around, at the default tolerance: 5040
/// triangles.
const RADIUS_STEP: f64 = 3e-5;
/// The scene's size against the default camera's view, which moves away by
/// as much, so the image is that of spheres of radius 0.27.
const SCENE_SCALE: f64 = 1.0 / 0.27;
/// Picks on a grid of this many columns and rows, one after the other.
const PICK_GRID: (u32, u32) = (10, 5);
const PICK_INTERVAL: Duration = Duration::from_millis(10);
/// The import: a sphere of this radius, at this tolerance, about 1M triangles.
const IMPORT_RADIUS: f64 = 20.0;
const IMPORT_TOLERANCE: f64 = 2e-4;
/// The hole drags' mesh: the import's sphere, about 100,000 triangles.
const HOLE_MESH_TOLERANCE: f64 = 2e-3;
/// A drag's steps, one per raw motion of a 1000 Hz mouse, a fifth of its
/// first diameter wider in all.
const HOLE_STEPS: u32 = 1000;
/// The first diameter in the box and in the mesh, as `5 Enter` would type it.
const HOLE_DIAMETERS: [f64; 2] = [0.5, 5.0];
/// From the document's change until the hover pick of the drawn frame answered.
const HOLE_AIM: Duration = Duration::from_millis(300);
/// From the click until the hole's first result is drawn.
const HOLE_TIMEOUT: Duration = Duration::from_secs(10);
/// The extrude drag: a circle of this radius on the top of a box of this
/// edge, dragged this many raw motions of a pixel upward, one per
/// millisecond.
const EXTRUDE_RADIUS: f64 = 2.0;
const EXTRUDE_BOX: f64 = 10.0;
const EXTRUDE_STEPS: u32 = 1000;
/// Task Manager's MB.
const MB: f64 = 1024.0 * 1024.0;

enum Phase {
    /// Until the first frame is on screen.
    Launch,
    Settle {
        until: Instant,
    },
    Idle {
        until: Instant,
        /// The frame and wakeup counts at the start.
        frames: u64,
        wakeups: u64,
        real_input_wakeups: u64,
    },
    Orbit {
        scene: bool,
        until: Instant,
        next_motion: Instant,
    },
    Ui {
        step: u32,
        next: Instant,
    },
    /// The scene was committed; until a frame drew it.
    Load {
        committed: Instant,
    },
    SceneSettle {
        until: Instant,
    },
    Pick {
        step: u32,
        next: Instant,
        /// The running pick: when it was asked for, and the main thread's
        /// time spent on it so far.
        asked: Option<(Instant, Duration)>,
    },
    /// The file was dropped; until a frame drew its import.
    Import {
        dropped: Instant,
    },
    ImportSettle {
        until: Instant,
    },
    /// A hole drag, in the box or in the mesh. `next` is when the state
    /// acts, or when a state that waits gives up.
    Hole {
        mesh: bool,
        state: HoleState,
        next: Instant,
    },
    /// After the hole drags, until their last jobs ran out.
    ExtrudeSettle {
        until: Instant,
    },
    /// The extrude drag on `body`: `step` is the next motion, due at
    /// `next`, and `generation` the result drawn last.
    Extrude {
        body: BodyId,
        step: u32,
        generation: u64,
        next: Instant,
    },
    Done,
    /// Ended early, for the reason given.
    Failed(&'static str),
}

#[derive(Clone, Copy)]
enum HoleState {
    /// The tool waits; the cursor is on the body, its hover pick on the way.
    Aim,
    /// Clicked; until the hole's first result is drawn.
    Clicked,
    /// The difference `hole` is dragged, `step` is the next, and
    /// `generation` the result drawn last.
    Dragging { hole: BodyId, step: u32, generation: u64 },
}

struct OrbitFrame {
    present_id: u64,
    cpu: Duration,
    gpu: Option<GpuTime>,
    /// The oldest input the frame shows.
    input: Option<Instant>,
    shown: Option<Shown>,
}

pub struct Bench {
    /// The start of `main`.
    launch: Instant,
    phase: Phase,
    /// The first frame's present id, and when it reached the screen. The
    /// GPU sometimes never reports a frame, so nothing waits for this.
    first_frame: Option<u64>,
    first_shown: Option<Instant>,
    idle_frames: u64,
    idle_wakeups: u64,
    idle_real_input_wakeups: u64,
    /// Real input arrived since the last wakeup. It is ignored, but it still
    /// wakes the loop, and the window messages around it do too.
    real_input: bool,
    real_input_wakeups: u64,
    private_working_set: Option<u64>,
    /// From the commit of the scene to the end of the frame that drew it.
    scene_load: Option<Duration>,
    /// What the scene added to the private working set.
    scene_working_set: Option<u64>,
    /// GPU memory of the scene's meshes and instances.
    scene_render_data: Option<u64>,
    /// A search tree over the scene's triangles: its build time in ms, its
    /// bytes and the triangles.
    scene_tree: Option<(f64, usize, usize)>,
    /// Per pick, in ms: the main thread's time on it, and the time from
    /// asking to the answer. How many hit a body.
    picks: Vec<f64>,
    pick_answers: Vec<f64>,
    pick_hits: u32,
    /// A box select over the whole viewport: its time in ms, and the bodies
    /// it found.
    box_select: Option<(f64, usize)>,
    /// The file the import reads, written before it starts.
    import_file: Option<PathBuf>,
    /// The private working set before the drop, its triangles, from the
    /// drop to the frame that drew it, and what it added to the working set.
    import_before: Option<u64>,
    import_triangles: Option<usize>,
    import_load: Option<Duration>,
    import_working_set: Option<u64>,
    /// Per hole drag (box, mesh), how old each result was when a frame drew
    /// it, in ms from the step that asked for it, and the mesh's triangles.
    hole_steps: [Vec<f64>; 2],
    hole_mesh_triangles: Option<usize>,
    /// How old each result of the extrude drag was when a frame drew it.
    extrude_steps: Vec<f64>,
    refresh_hz: Option<f64>,
    /// The device's name, which the history's baselines match on.
    gpu: Option<String>,
    /// The time of the oldest synthetic input no frame has shown yet.
    unshown_input: Option<Instant>,
    /// The orbit without and with the scene.
    orbits: [Vec<OrbitFrame>; 2],
    /// UI update times of the UI phase's frames, in ms.
    ui_updates: Vec<f64>,
    /// The GPU reports when frames are on screen. Without it, a frame
    /// counts as shown when present returns.
    on_screen_known: bool,
}

impl Bench {
    pub fn new(launch: Instant) -> Self {
        Self {
            launch,
            phase: Phase::Launch,
            first_frame: None,
            first_shown: None,
            idle_frames: 0,
            idle_wakeups: 0,
            idle_real_input_wakeups: 0,
            real_input: false,
            real_input_wakeups: 0,
            private_working_set: None,
            scene_load: None,
            scene_working_set: None,
            scene_render_data: None,
            scene_tree: None,
            picks: Vec::new(),
            pick_answers: Vec::new(),
            pick_hits: 0,
            box_select: None,
            import_file: None,
            import_before: None,
            import_triangles: None,
            import_load: None,
            import_working_set: None,
            hole_steps: [Vec::new(), Vec::new()],
            hole_mesh_triangles: None,
            extrude_steps: Vec::new(),
            refresh_hz: None,
            gpu: None,
            unshown_input: None,
            orbits: [Vec::new(), Vec::new()],
            ui_updates: Vec::new(),
            on_screen_known: true,
        }
    }

    /// Box selects the whole viewport in the body mode, as `B` and a drag
    /// over it would. The main thread waits for it.
    fn box_select(&mut self, app: &mut App) {
        let Some(renderer) = &mut app.renderer else {
            return;
        };
        let Some(viewport) = renderer.viewport() else {
            return;
        };
        let start = Instant::now();
        if let Ok(hits) = renderer.box_pick(viewport, PickMode::Bodies, app.ui.scale_factor) {
            let mut bodies: Vec<_> = hits.into_iter().map(|(body, _)| body).collect();
            bodies.dedup();
            self.box_select = Some((ms(start.elapsed()), bodies.len()));
        }
    }

    /// When the loop must wake for the next step.
    pub fn deadline(&self) -> Option<Instant> {
        match self.phase {
            Phase::Launch => Some(self.launch + LAUNCH_TIMEOUT),
            Phase::Done | Phase::Failed(_) | Phase::Load { .. } | Phase::Import { .. } => None,
            Phase::Settle { until }
            | Phase::Idle { until, .. }
            | Phase::SceneSettle { until }
            | Phase::ImportSettle { until }
            | Phase::ExtrudeSettle { until } => Some(until),
            Phase::Hole { next, .. } | Phase::Extrude { next, .. } => Some(next),
            Phase::Pick {
                next, asked: None, ..
            } => Some(next),
            // The renderer's pick deadline wakes the loop for the answer.
            Phase::Pick { asked: Some(_), .. } => None,
            Phase::Orbit {
                until, next_motion, ..
            } => Some(next_motion.min(until)),
            Phase::Ui { next, .. } => Some(next),
        }
    }

    /// Runs the steps that are due. Called at the start of every wakeup.
    pub fn step(&mut self, app: &mut App, event_loop: &ActiveEventLoop, now: Instant) {
        if std::mem::take(&mut self.real_input) {
            self.real_input_wakeups += 1;
        }
        match self.phase {
            Phase::Launch if now >= self.launch + LAUNCH_TIMEOUT => {
                self.phase = Phase::Failed("no frame drawn within 5 s");
                event_loop.exit();
            }
            Phase::Settle { until } if now >= until => {
                self.phase = Phase::Idle {
                    until: now + IDLE,
                    frames: app.stats.frames(),
                    wakeups: app.stats.wakeups(),
                    real_input_wakeups: self.real_input_wakeups,
                };
            }
            Phase::Idle {
                until,
                frames,
                wakeups,
                real_input_wakeups,
            } if now >= until => {
                self.idle_frames = app.stats.frames() - frames;
                self.idle_real_input_wakeups = self.real_input_wakeups - real_input_wakeups;
                // The wakeup that ends the phase is the bench's own.
                self.idle_wakeups = app.stats.wakeups() - wakeups - 1;
                self.private_working_set = system::private_working_set();
                self.start_orbit(app, event_loop, now, false);
            }
            Phase::SceneSettle { until } if now >= until => {
                self.scene_working_set = system::private_working_set()
                    .zip(self.private_working_set)
                    .map(|(scene, idle)| scene.saturating_sub(idle));
                self.scene_render_data = app.renderer.as_ref().map(Renderer::scene_memory);
                self.scene_tree = Some(scene_tree(&app.doc));
                self.phase = Phase::Pick {
                    step: 0,
                    next: now,
                    asked: None,
                };
            }
            Phase::ImportSettle { until } if now >= until => {
                self.import_working_set = system::private_working_set()
                    .zip(self.import_before)
                    .map(|(after, before)| after.saturating_sub(before));
                if let Some(path) = self.import_file.take() {
                    let _ = fs::remove_file(path);
                }
                self.start_hole(app, now, false);
            }
            Phase::Hole { mesh, state, next } => self.hole_step(app, event_loop, now, mesh, state, next),
            Phase::ExtrudeSettle { until } if now >= until => self.start_extrude(app, event_loop, now),
            Phase::Extrude { body, step, generation, next } if now >= next => {
                if app.derived.failed() {
                    self.phase = Phase::Failed("an extrude could not be computed");
                    return event_loop.exit();
                }
                if step == EXTRUDE_STEPS {
                    if self.extrude_steps.is_empty() {
                        self.phase = Phase::Failed("the extrude drag drew no result");
                        return event_loop.exit();
                    }
                    app.run(event_loop, Action::ConfirmModal);
                    self.phase = Phase::Done;
                    return event_loop.exit();
                }
                app.mouse_motion(0.0, -1.0);
                self.phase = Phase::Extrude { body, step: step + 1, generation, next: next + MOTION_INTERVAL };
            }
            Phase::Pick {
                step,
                asked: Some((asked, spent)),
                ..
            } => {
                let Some(renderer) = &mut app.renderer else {
                    return;
                };
                let start = Instant::now();
                let answer = renderer.take_pick();
                let spent = spent + start.elapsed();
                self.phase = match answer {
                    Ok(Some(hit)) => {
                        self.picks.push(ms(spent));
                        self.pick_answers.push(ms(start - asked));
                        self.pick_hits += hit.is_some() as u32;
                        Phase::Pick {
                            step: step + 1,
                            next: now + PICK_INTERVAL,
                            asked: None,
                        }
                    }
                    Ok(None) => Phase::Pick {
                        step,
                        next: now,
                        asked: Some((asked, spent)),
                    },
                    Err(_) => Phase::Failed("GPU lost during a pick"),
                };
            }
            Phase::Pick { step, next, .. } if now >= next => {
                let (columns, rows) = PICK_GRID;
                if step == columns * rows {
                    self.box_select(app);
                    return self.start_orbit(app, event_loop, now, true);
                }
                let Some(renderer) = &mut app.renderer else {
                    return;
                };
                let Some(viewport) = renderer.viewport() else {
                    self.phase = Phase::Failed("no viewport to pick in");
                    return event_loop.exit();
                };
                let at = |i: u32, n: u32, offset: i32, len: u32| {
                    offset as f64 + (i as f64 + 0.5) / n as f64 * len as f64
                };
                let cursor = PhysicalPosition::new(
                    at(
                        step % columns,
                        columns,
                        viewport.offset.x,
                        viewport.extent.width,
                    ),
                    at(
                        step / columns,
                        rows,
                        viewport.offset.y,
                        viewport.extent.height,
                    ),
                );
                let start = Instant::now();
                let asked = renderer.request_pick(cursor, app.ui.scale_factor, PickMode::Mixed);
                self.phase = match asked {
                    Ok(()) => Phase::Pick {
                        step,
                        next,
                        asked: Some((start, start.elapsed())),
                    },
                    Err(_) => Phase::Failed("GPU lost during a pick"),
                };
            }
            Phase::Orbit {
                scene,
                until,
                mut next_motion,
            } => {
                // Motion the loop slept through (during a frame) arrives late,
                // as a real mouse's would, and counts from when it was due.
                while next_motion <= now && next_motion < until {
                    app.mouse_motion(ORBIT_MOTION.0, ORBIT_MOTION.1);
                    self.unshown_input.get_or_insert(next_motion);
                    next_motion += MOTION_INTERVAL;
                }
                self.phase = if now >= until && scene {
                    app.window_input(event_loop, middle_button(ElementState::Released));
                    self.start_import(app, event_loop)
                } else if now >= until {
                    app.window_input(event_loop, middle_button(ElementState::Released));
                    self.gpu = app.renderer.as_ref().map(Renderer::gpu_name);
                    // The orbit's frames taught the renderer the refresh; the
                    // monitor's own figure can belong to another monitor.
                    self.refresh_hz = app
                        .renderer
                        .as_ref()
                        .and_then(Renderer::refresh)
                        .map(|refresh| 1.0 / refresh.as_secs_f64())
                        .or_else(|| {
                            let monitor = app.window.as_ref()?.current_monitor()?;
                            Some(monitor.refresh_rate_millihertz()? as f64 / 1000.0)
                        });
                    Phase::Ui {
                        step: 0,
                        next: now + UI_INTERVAL,
                    }
                } else {
                    Phase::Orbit {
                        scene,
                        until,
                        next_motion,
                    }
                };
            }
            Phase::Ui { step, next } if now >= next => {
                if step < SWEEP_STEPS {
                    let panel_x = app
                        .renderer
                        .as_ref()
                        .and_then(Renderer::viewport)
                        .map_or(0.0, |viewport| viewport.offset.x as f64 / 2.0);
                    let y = (step as f64 + 0.5) / SWEEP_STEPS as f64 * app.size.height as f64;
                    app.window_input(event_loop, cursor_moved(PhysicalPosition::new(panel_x, y)));
                } else if step < SWEEP_STEPS + TOGGLES {
                    app.run(event_loop, Action::TogglePanel);
                } else {
                    add_scene(app);
                    self.phase = Phase::Load { committed: now };
                    return;
                }
                self.phase = Phase::Ui {
                    step: step + 1,
                    next: now + UI_INTERVAL,
                };
            }
            _ => {}
        }
    }

    /// Whether the run asks for picks and takes their answers itself.
    pub fn takes_picks(&self) -> bool {
        matches!(self.phase, Phase::Pick { .. })
    }

    /// Real input arrived; the run ignores it.
    pub fn ignore_input(&mut self) {
        self.real_input = true;
    }

    /// A press over the viewport's centre, which starts the orbit modal.
    fn start_orbit(
        &mut self,
        app: &mut App,
        event_loop: &ActiveEventLoop,
        now: Instant,
        scene: bool,
    ) {
        if let Some(center) = viewport_center(app) {
            app.window_input(event_loop, cursor_moved(center));
            app.window_input(event_loop, middle_button(ElementState::Pressed));
        }
        self.phase = Phase::Orbit {
            scene,
            until: now + ORBIT,
            next_motion: now,
        };
    }

    /// Writes the file, then drops it on the window, as a real drop would.
    fn start_import(&mut self, app: &mut App, event_loop: &ActiveEventLoop) -> Phase {
        let path = std::env::temp_dir().join(format!("cad-bench-{}.stl", std::process::id()));
        let sphere = Shape::Sphere { radius: IMPORT_RADIUS }.mesh(IMPORT_TOLERANCE);
        let bytes = write_stl((0..sphere.triangles.len() as u32).map(|t| sphere.corners(t)));
        if fs::write(&path, bytes).is_err() {
            event_loop.exit();
            return Phase::Failed("cannot write the file to import");
        }
        self.import_triangles = Some(sphere.triangles.len());
        drop(sphere);
        self.import_before = system::private_working_set();
        self.import_file = Some(path.clone());
        let dropped = Instant::now();
        app.window_input(event_loop, WindowEvent::DroppedFile(path));
        Phase::Import { dropped }
    }

    /// Replaces the document with a box of edge 2 or the mesh, framed, starts the
    /// Hole tool and moves the cursor to the viewport's centre.
    fn start_hole(&mut self, app: &mut App, now: Instant, mesh: bool) {
        let mut doc = Document::default();
        if mesh {
            let sphere = Shape::Sphere { radius: IMPORT_RADIUS }.mesh(HOLE_MESH_TOLERANCE);
            let triangles: Vec<[u32; 3]> = sphere.triangles.iter().map(|t| t.points).collect();
            let (mesh, report) = import(&sphere.points, &triangles, FACE_ANGLE);
            self.hole_mesh_triangles = Some(mesh.triangles.len());
            let feature = doc.new_import("sphere".into(), mesh, report);
            doc.commit(doc.adding(vec![feature]));
        } else {
            let feature = doc.new_solid(Shape::Box { size: Vec3::ONE * 2.0 }, Transform::IDENTITY);
            doc.commit(doc.adding(vec![feature]));
        }
        app.replace_document(doc);
        app.start_hole();
        if let Some(center) = viewport_center(app) {
            app.cursor = center;
            app.pending_move = true;
        }
        self.phase = Phase::Hole {
            mesh,
            state: HoleState::Aim,
            next: now + HOLE_AIM,
        };
    }

    /// Replaces the document with a box and a circle sketched on its top
    /// face, selects the circle's region and starts the extrude on it, as
    /// `E` would.
    fn start_extrude(&mut self, app: &mut App, event_loop: &ActiveEventLoop, now: Instant) {
        let mut doc = Document::default();
        let block = doc.new_solid(Shape::Box { size: Vec3::ONE * EXTRUDE_BOX }, Transform::IDENTITY);
        let body = block.id.body();
        doc.commit(doc.adding(vec![block]));
        let top = (0..doc.face_count(body))
            .filter_map(|f| Some((doc.face_ref(body, f)?, doc.face_frame(body, f)?)))
            .find(|(_, frame)| frame.rotation.rotate(Vec3::Z).z > 0.5);
        let Some((face, fallback)) = top else {
            self.phase = Phase::Failed("the box has no top face");
            return event_loop.exit();
        };
        let mut sketch = Sketch::new();
        let _ = sketch.add_circle(Sketch::ORIGIN, EXTRUDE_RADIUS);
        let plane = SketchPlane::OnFace { face, fallback };
        let feature = doc.new_feature(FeatureKind::Sketch(SketchFeature { plane, sketch, references: Default::default() }));
        let id = feature.id;
        doc.commit(doc.adding(vec![feature]));
        let regions: Vec<Selected> = doc.regions(id).iter().map(|r| Selected::Region(id, r.name.clone())).collect();
        app.replace_document(doc);
        app.selection.replace(regions);
        app.run(event_loop, Action::Extrude);
        self.phase = Phase::Extrude { body, step: 0, generation: 0, next: now };
    }

    /// Runs the hole drag's state that is due.
    fn hole_step(
        &mut self,
        app: &mut App,
        event_loop: &ActiveEventLoop,
        now: Instant,
        mesh: bool,
        state: HoleState,
        next: Instant,
    ) {
        if app.derived.failed() {
            self.phase = Phase::Failed("a hole could not be computed");
            return event_loop.exit();
        }
        let diameter = |step: u32| HOLE_DIAMETERS[mesh as usize] * (1.0 + 0.2 * (step + 1) as f64 / HOLE_STEPS as f64);
        let (state, next) = match state {
            HoleState::Aim if now >= next => {
                app.window_input(event_loop, left_button(ElementState::Pressed));
                app.window_input(event_loop, left_button(ElementState::Released));
                (HoleState::Clicked, now + HOLE_TIMEOUT)
            }
            HoleState::Dragging { step, .. } if step == HOLE_STEPS && now >= next => {
                if self.hole_steps[mesh as usize].is_empty() {
                    self.phase = Phase::Failed("a hole drag drew no result");
                    return event_loop.exit();
                }
                // The drag ends where it is, as a release commits it.
                let shown = Field::Diameter.shown(diameter(step - 1), &app.display);
                app.adjust_last_op(Field::Diameter, ValueChange::Commit(shown));
                match mesh {
                    false => self.start_hole(app, now, true),
                    true => self.phase = Phase::ExtrudeSettle { until: now + SETTLE },
                }
                return;
            }
            HoleState::Dragging { hole, step, generation } if now >= next => {
                let shown = Field::Diameter.shown(diameter(step), &app.display);
                app.adjust_last_op(Field::Diameter, ValueChange::Preview(shown));
                let state = HoleState::Dragging {
                    hole,
                    step: step + 1,
                    generation,
                };
                (state, next + MOTION_INTERVAL)
            }
            HoleState::Clicked if now >= next => {
                self.phase = Phase::Failed("a hole waited too long for its first result");
                return event_loop.exit();
            }
            state => (state, next),
        };
        self.phase = Phase::Hole { mesh, state, next };
    }

    /// Called after every drawn frame, with the id of its present.
    pub fn frame(&mut self, flags: RedrawFlags, sample: &FrameSample, present_id: u64, app: &App) {
        let input = self.unshown_input.take();
        if let Some(gpu) = sample.previous_gpu
            && let Some(previous) = self
                .orbits
                .iter_mut()
                .filter_map(|frames| frames.last_mut())
                .find(|frame| frame.present_id + 1 == present_id)
        {
            previous.gpu = Some(gpu);
        }
        match self.phase {
            Phase::Launch => {
                self.first_frame = Some(present_id);
                self.phase = Phase::Settle {
                    until: Instant::now() + SETTLE,
                };
            }
            Phase::Orbit { scene, .. } if flags.contains(RedrawFlags::CAMERA) => {
                self.orbits[scene as usize].push(OrbitFrame {
                    present_id,
                    cpu: sample.frame,
                    gpu: None,
                    input,
                    shown: None,
                });
            }
            Phase::Ui { .. } if flags.contains(RedrawFlags::UI) => {
                self.ui_updates.push(ms(sample.ui_update));
            }
            Phase::Load { committed } if flags.contains(RedrawFlags::GEOMETRY) => {
                let now = Instant::now();
                self.scene_load = Some(now - committed);
                self.phase = Phase::SceneSettle {
                    until: now + SETTLE,
                };
            }
            Phase::Hole { mesh, state, next } if flags.contains(RedrawFlags::GEOMETRY) => {
                let now = Instant::now();
                let state = match state {
                    HoleState::Clicked => match app.panels.last_op {
                        Some(LastOp::Hole { target: hole, .. }) => app.derived.shown(hole).map(|shown| {
                            let state = HoleState::Dragging {
                                hole,
                                step: 0,
                                generation: shown.generation,
                            };
                            (state, now)
                        }),
                        _ => None,
                    },
                    HoleState::Dragging { hole, step, generation } => app
                        .derived
                        .shown(hole)
                        .filter(|shown| shown.generation != generation)
                        .map(|shown| {
                            self.hole_steps[mesh as usize].push(ms(now - shown.asked));
                            (HoleState::Dragging { hole, step, generation: shown.generation }, next)
                        }),
                    HoleState::Aim => None,
                };
                if let Some((state, next)) = state {
                    self.phase = Phase::Hole { mesh, state, next };
                }
            }
            Phase::Extrude { body, step, generation, next } if flags.contains(RedrawFlags::GEOMETRY) => {
                if let Some(shown) = app.derived.shown(body).filter(|shown| shown.generation != generation) {
                    self.extrude_steps.push(ms(Instant::now() - shown.asked));
                    self.phase = Phase::Extrude { body, step, generation: shown.generation, next };
                }
            }
            Phase::Import { dropped } if flags.contains(RedrawFlags::GEOMETRY) => {
                let now = Instant::now();
                self.import_load = Some(now - dropped);
                self.phase = Phase::ImportSettle {
                    until: now + SETTLE,
                };
            }
            _ => {}
        }
    }

    /// A frame reached the screen.
    pub fn shown(&mut self, shown: &Shown) {
        self.on_screen_known &= shown.on_screen;
        if self.first_frame == Some(shown.id) {
            self.first_shown = Some(shown.at);
        }
        if let Some(frame) = self
            .orbits
            .iter_mut()
            .flatten()
            .rev()
            .find(|frame| frame.present_id == shown.id)
        {
            frame.shown = Some(*shown);
        }
    }

    /// Prints the results and appends them to the history. Returns the process exit code: 1 if a budget is broken.
    pub fn finish(mut self) -> i32 {
        match self.phase {
            Phase::Done => {}
            Phase::Failed(reason) => {
                eprintln!("cad --bench: {reason}");
                return 1;
            }
            _ => {
                eprintln!("cad --bench: the window closed before the run ended");
                return 1;
            }
        }
        let measures = self.measures();

        let profile = if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        };
        let refresh = self
            .refresh_hz
            .map_or(String::new(), |hz| format!(", {hz:.1} Hz"));
        println!("\ncad --bench ({profile}{refresh})");
        print!("{}", report::table(&measures));
        if self.idle_real_input_wakeups > 0 {
            println!("  real input woke the idle app: run again without touching its window");
        }
        if !self.on_screen_known {
            println!("  the GPU does not report frames on screen: input to image ends at present");
        }

        let unix_time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_secs());
        // Commas would split the history's cell.
        let gpu = self.gpu.as_deref().unwrap_or_default().replace(',', " ");
        let context = [
            ("unix_time", unix_time.to_string()),
            ("commit", system::commit().unwrap_or_default()),
            ("profile", profile.to_string()),
            (
                "refresh_hz",
                self.refresh_hz
                    .map_or(String::new(), |hz| format!("{hz:.3}")),
            ),
            ("gpu", gpu.clone()),
        ];

        let path = Path::new(system::MANIFEST_DIR)
            .join("bench")
            .join("history.csv");
        let history = fs::read_to_string(&path).unwrap_or_default();
        let worse = match self.refresh_hz {
            Some(refresh_hz) => {
                let machine = report::Machine {
                    gpu: &gpu,
                    profile,
                    refresh_hz,
                };
                let (worse, runs) = report::regressions(&history, &machine, &measures);
                if runs == 0 {
                    println!("  no earlier runs on this GPU and refresh to compare with");
                } else {
                    println!("  against the median of the last {runs} runs on {gpu}:");
                    print!("{}", report::regression_table(&worse));
                }
                worse.len()
            }
            None => 0,
        };
        write_history(
            &path,
            &report::append_history(&history, &report::history_cells(&context, &measures)),
        );

        let broken = measures.iter().filter(|m| m.broken()).count();
        if broken > 0 || worse > 0 {
            println!("cad --bench: {broken} budget(s) broken, {worse} value(s) worse than before");
            return 1;
        }
        0
    }

    fn measures(&mut self) -> Vec<Measure> {
        let period_ms = self.refresh_hz.map(|hz| 1000.0 / hz);
        let [mut orbit, mut scene] =
            [0, 1].map(|i| OrbitStats::new(&self.orbits[i], self.refresh_hz));
        let latency_max = report::max(&orbit.latency);

        let measure = |key, name, unit, value: Option<f64>, limit| Measure {
            key,
            name,
            unit,
            value: value.map_or(Value::Unmeasured, Value::Number),
            limit,
            judged: true,
            watch: None,
            workload: None,
        };
        vec![
            measure(
                "program_size_mb",
                "program size",
                "MB",
                system::program_size().map(|bytes| bytes as f64 / MB),
                Limit::AtMost(20.0),
            )
            .watched(0.5),
            measure(
                "launch_s",
                "launch to first image",
                "s",
                self.first_shown
                    .map(|shown| (shown - self.launch).as_secs_f64()),
                Limit::AtMost(0.5),
            )
            .watched(0.05),
            measure(
                "idle_frames",
                "idle frames in 5 s",
                "",
                Some(self.idle_frames as f64),
                Limit::AtMost(0.0),
            ),
            measure(
                "idle_wakeups",
                "idle wakeups in 5 s",
                "",
                Some(self.idle_wakeups as f64),
                Limit::AtMost(0.0),
            ),
            measure(
                "idle_real_input_wakeups",
                "idle wakeups by real input",
                "",
                Some(self.idle_real_input_wakeups as f64),
                Limit::None,
            ),
            measure(
                "private_working_set_mb",
                "private working set, idle",
                "MB",
                self.private_working_set.map(|bytes| bytes as f64 / MB),
                Limit::AtMost(100.0),
            )
            .driver_decided()
            .watched(3.0),
            measure(
                "orbit_frames_per_vblank",
                "orbit frames per refresh",
                "",
                orbit.frames_per_vblank,
                Limit::AtLeast(0.95),
            )
            .driver_decided(),
            measure(
                "orbit_cpu_median_ms",
                "orbit frame CPU, median",
                "ms",
                report::median(&mut orbit.cpu),
                Limit::None,
            )
            .watched(0.3),
            measure(
                "orbit_cpu_max_ms",
                "orbit frame CPU, max",
                "ms",
                report::max(&orbit.cpu),
                Limit::None,
            ),
            measure(
                "orbit_gpu_median_ms",
                "orbit frame GPU, median",
                "ms",
                report::median(&mut orbit.gpu),
                Limit::None,
            )
            .watched(0.1),
            measure(
                "orbit_gpu_max_ms",
                "orbit frame GPU, max",
                "ms",
                report::max(&orbit.gpu),
                Limit::None,
            ),
            measure(
                "ui_update_median_ms",
                "UI update, median",
                "ms",
                report::median(&mut self.ui_updates),
                Limit::None,
            )
            .watched(0.02),
            measure(
                "ui_update_max_ms",
                "UI update, max",
                "ms",
                report::max(&self.ui_updates),
                Limit::AtMost(2.0),
            ),
            measure(
                "orbit_shown_after_median_ms",
                "orbit shown after, median",
                "ms",
                report::median(&mut orbit.shown_after),
                Limit::None,
            ),
            measure(
                "orbit_shown_after_max_ms",
                "orbit shown after, max",
                "ms",
                report::max(&orbit.shown_after),
                Limit::None,
            ),
            measure(
                "input_to_image_median_ms",
                "input to image, median",
                "ms",
                report::median(&mut orbit.latency),
                Limit::None,
            ),
            measure(
                "input_to_image_max_ms",
                "input to image, max",
                "ms",
                latency_max,
                Limit::None,
            ),
            measure(
                "input_to_image_max_frames",
                "input to image, max",
                "frames",
                latency_max.zip(period_ms).map(|(max, period)| max / period),
                Limit::AtMost(2.0),
            )
            .driver_decided(),
            measure(
                "scene_triangles",
                "scene: triangles",
                "",
                self.scene_tree.map(|(.., triangles)| triangles as f64),
                Limit::None,
            ),
            measure(
                "scene_load_s",
                "scene: commit to drawn",
                "s",
                self.scene_load.map(|load| load.as_secs_f64()),
                Limit::None,
            ),
            measure(
                "scene_working_set_mb",
                "scene: added working set",
                "MB",
                self.scene_working_set.map(|bytes| bytes as f64 / MB),
                Limit::AtMost(100.0),
            )
            .driver_decided()
            .watched(3.0)
            .of("scene_triangles"),
            measure(
                "scene_render_data_mb",
                "scene: render data",
                "MB",
                self.scene_render_data.map(|bytes| bytes as f64 / MB),
                Limit::None,
            )
            .watched(0.5)
            .of("scene_triangles"),
            measure(
                "scene_tree_ms",
                "scene: search tree, build",
                "ms",
                self.scene_tree.map(|(ms, ..)| ms),
                Limit::None,
            )
            .watched(20.0)
            .of("scene_triangles"),
            measure(
                "scene_tree_mb",
                "scene: search tree, memory",
                "MB",
                self.scene_tree.map(|(_, bytes, _)| bytes as f64 / MB),
                Limit::None,
            )
            .watched(0.5)
            .of("scene_triangles"),
            measure(
                "pick_median_ms",
                "scene: pick main thread, median",
                "ms",
                report::median(&mut self.picks),
                Limit::None,
            )
            .watched(0.05)
            .of("scene_triangles"),
            measure(
                "pick_max_ms",
                "scene: pick main thread, max",
                "ms",
                report::max(&self.picks),
                Limit::AtMost(0.5),
            ),
            measure(
                "pick_answer_median_ms",
                "scene: pick answer, median",
                "ms",
                report::median(&mut self.pick_answers),
                Limit::None,
            ),
            measure(
                "pick_answer_max_ms",
                "scene: pick answer, max",
                "ms",
                report::max(&self.pick_answers),
                Limit::None,
            ),
            measure(
                "pick_hits",
                "scene: picks that hit",
                "",
                Some(self.pick_hits as f64),
                Limit::None,
            ),
            measure(
                "box_select_ms",
                "scene: box select, whole viewport",
                "ms",
                self.box_select.map(|(ms, _)| ms),
                Limit::None,
            )
            .watched(3.0)
            .of("scene_triangles"),
            measure(
                "box_select_bodies",
                "scene: bodies box selected",
                "",
                self.box_select.map(|(_, bodies)| bodies as f64),
                Limit::None,
            ),
            measure(
                "scene_orbit_frames_per_vblank",
                "scene: orbit frames per refresh",
                "",
                scene.frames_per_vblank,
                Limit::AtLeast(0.95),
            )
            .driver_decided(),
            measure(
                "scene_orbit_cpu_median_ms",
                "scene: orbit frame CPU, median",
                "ms",
                report::median(&mut scene.cpu),
                Limit::None,
            )
            .watched(0.3)
            .of("scene_triangles"),
            measure(
                "scene_orbit_cpu_max_ms",
                "scene: orbit frame CPU, max",
                "ms",
                report::max(&scene.cpu),
                Limit::None,
            ),
            measure(
                "scene_orbit_gpu_median_ms",
                "scene: orbit frame GPU, median",
                "ms",
                report::median(&mut scene.gpu),
                Limit::None,
            )
            .watched(0.3)
            .of("scene_triangles"),
            measure(
                "scene_orbit_gpu_max_ms",
                "scene: orbit frame GPU, max",
                "ms",
                report::max(&scene.gpu),
                Limit::None,
            ),
            measure(
                "scene_orbit_scene_pass_median_ms",
                "scene: orbit scene pass GPU, median",
                "ms",
                report::median(&mut scene.scene_pass),
                Limit::None,
            ),
            measure(
                "import_triangles",
                "import: triangles",
                "",
                self.import_triangles.map(|n| n as f64),
                Limit::None,
            ),
            measure(
                "import_s",
                "import: drop to drawn",
                "s",
                self.import_load.map(|load| load.as_secs_f64()),
                Limit::None,
            )
            .watched(0.1)
            .of("import_triangles"),
            measure(
                "import_working_set_mb",
                "import: added working set",
                "MB",
                self.import_working_set.map(|bytes| bytes as f64 / MB),
                Limit::AtMost(100.0),
            )
            .driver_decided()
            .watched(3.0)
            .of("import_triangles"),
            measure(
                "hole_box_drag_median_ms",
                "hole in a box: result age, median",
                "ms",
                report::median(&mut self.hole_steps[0]),
                Limit::None,
            )
            .watched(0.5),
            measure(
                "hole_box_drag_max_ms",
                "hole in a box: result age, max",
                "ms",
                report::max(&self.hole_steps[0]),
                Limit::AtMost(16.0),
            ),
            measure(
                "hole_mesh_triangles",
                "hole in a mesh: triangles",
                "",
                self.hole_mesh_triangles.map(|n| n as f64),
                Limit::None,
            ),
            measure(
                "hole_mesh_drag_median_ms",
                "hole in a mesh: result age, median",
                "ms",
                report::median(&mut self.hole_steps[1]),
                Limit::None,
            )
            .watched(3.0)
            .of("hole_mesh_triangles"),
            measure(
                "hole_mesh_drag_max_ms",
                "hole in a mesh: result age, max",
                "ms",
                report::max(&self.hole_steps[1]),
                Limit::AtMost(100.0),
            ),
            measure(
                "extrude_drag_median_ms",
                "extrude on a box: result age, median",
                "ms",
                report::median(&mut self.extrude_steps),
                Limit::None,
            )
            .watched(0.5),
            measure(
                "extrude_drag_max_ms",
                "extrude on a box: result age, max",
                "ms",
                report::max(&self.extrude_steps),
                Limit::AtMost(16.0),
            ),
        ]
    }
}

/// What an orbit's frames show, in ms.
struct OrbitStats {
    cpu: Vec<f64>,
    /// The GPU's time on the whole frame and on its scene pass.
    gpu: Vec<f64>,
    scene_pass: Vec<f64>,
    /// From the oldest input a frame shows to the frame on screen.
    latency: Vec<f64>,
    shown_after: Vec<f64>,
    /// Frames shown per refresh between the first and the last frame on screen.
    frames_per_vblank: Option<f64>,
}

impl OrbitStats {
    fn new(frames: &[OrbitFrame], refresh_hz: Option<f64>) -> Self {
        let shown: Vec<(&OrbitFrame, Shown)> = frames
            .iter()
            .filter_map(|f| f.shown.map(|shown| (f, shown)))
            .collect();
        let frames_per_vblank = refresh_hz.map(|hz| match (shown.first(), shown.last()) {
            (Some((_, first)), Some((_, last))) if last.at > first.at => {
                (shown.len() - 1) as f64 / ((last.at - first.at).as_secs_f64() * hz)
            }
            _ => 0.0,
        });
        Self {
            cpu: frames.iter().map(|f| ms(f.cpu)).collect(),
            gpu: frames
                .iter()
                .filter_map(|f| f.gpu)
                .map(|gpu| ms(gpu.frame))
                .collect(),
            scene_pass: frames
                .iter()
                .filter_map(|f| f.gpu)
                .map(|gpu| ms(gpu.scene))
                .collect(),
            latency: shown
                .iter()
                .filter_map(|(f, shown)| f.input.map(|input| ms(shown.at - input)))
                .collect(),
            shown_after: shown.iter().map(|(_, s)| ms(s.after)).collect(),
            frames_per_vblank,
        }
    }
}

/// Commits the scene: spheres of distinct radii on a grid around the origin.
fn add_scene(app: &mut App) {
    let center = (GRID - 1) as f64 / 2.0;
    let bodies = (0..GRID.pow(3))
        .map(|i| {
            let [x, y, z] = [i % GRID, i / GRID % GRID, i / GRID / GRID]
                .map(|c| (c as f64 - center) * GRID_SPACING);
            let radius = SPHERE_RADIUS + i as f64 * RADIUS_STEP;
            app.doc
                .new_solid(Shape::Sphere { radius }, Transform::at(Vec3::new(x, y, z)))
        })
        .collect();
    app.commit(app.doc.adding(bodies));
    let start = OrbitCamera::default();
    app.view.camera = OrbitCamera { target: start.target * SCENE_SCALE, distance: start.distance * SCENE_SCALE, ..start };
    app.redraw.mark(RedrawFlags::CAMERA);
}

/// Builds a search tree over every triangle of the document, placed: its
/// build time in ms, without gathering the boxes, its bytes and the triangles.
fn scene_tree(doc: &Document) -> (f64, usize, usize) {
    let mut boxes = Vec::new();
    for solid in doc.bodies().iter().filter_map(|body| body.solid()) {
        let mesh = solid.source.mesh(doc.tolerance());
        let matrix = solid.transform.matrix();
        let points: Vec<Vec3> = mesh.points.iter().map(|&p| matrix.transform_point(p)).collect();
        boxes.extend(
            mesh.triangles
                .iter()
                .map(|t| Aabb::around(t.points.map(|i| points[i as usize]))),
        );
    }
    let start = Instant::now();
    let tree = Bvh::new(&boxes);
    (ms(start.elapsed()), tree.memory(), boxes.len())
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn cursor_moved(position: PhysicalPosition<f64>) -> WindowEvent {
    WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position,
    }
}

fn middle_button(state: ElementState) -> WindowEvent {
    WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state,
        button: MouseButton::Middle,
    }
}

fn left_button(state: ElementState) -> WindowEvent {
    WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state,
        button: MouseButton::Left,
    }
}

/// The viewport's centre as last drawn.
fn viewport_center(app: &App) -> Option<PhysicalPosition<f64>> {
    let viewport = app.renderer.as_ref().and_then(Renderer::viewport)?;
    Some(PhysicalPosition::new(
        viewport.offset.x as f64 + viewport.extent.width as f64 / 2.0,
        viewport.offset.y as f64 + viewport.extent.height as f64 / 2.0,
    ))
}

fn write_history(path: &Path, history: &str) {
    let written = path
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(path, history));
    if let Err(error) = written {
        eprintln!("cad --bench: cannot write {}: {error}", path.display());
    }
}

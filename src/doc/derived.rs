//! Geometry derived from the document: the meshes of top booleans, computed
//! on worker threads, cached by recipe and never part of the history. A
//! body shows its newest result until a newer one is ready. A newer request
//! replaces the one still queued for the same body, but one already running
//! finishes, so a drag shows results as fast as they come; a job stops only
//! once its result could no longer be shown.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use super::{BodyId, Document, Op, Recipe, Solid, Source};
use crate::kernel::Mesh;
use crate::kernel::boolean::{Csg, Error, Operand, evaluate};
use crate::kernel::mesh_index::MeshIndex;

/// Results kept per body, so an undo during a drag finds its mesh at once.
const RECENT: usize = 4;

/// A recipe as data: equal exactly for equal recipes.
type Key = Vec<u64>;

/// A body's mesh, ready to draw. A new one has a new generation.
#[derive(Clone)]
pub struct Shown {
    pub mesh: Arc<Mesh>,
    pub generation: u64,
    /// When the document asked for the recipe it is of.
    pub asked: Instant,
    key: Key,
}

pub struct Derived {
    shared: Arc<Shared>,
    done: Receiver<Done>,
    workers: Vec<JoinHandle<()>>,
    bodies: HashMap<BodyId, Entry>,
    next_generation: u64,
    /// Numbers requests in the order the document made them.
    next_request: u64,
}

struct Shared {
    queue: Mutex<Queue>,
    work: Condvar,
    /// Solids placed in the world with their indices, kept while a recipe
    /// uses them: a solid that does not change during a drag is indexed once.
    solids: Mutex<HashMap<Key, Arc<Placed>>>,
    notify: Box<dyn Fn() + Send + Sync>,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    closing: bool,
}

struct Placed {
    mesh: Mesh,
    index: MeshIndex,
}

struct Job {
    body: BodyId,
    key: Key,
    request: u64,
    asked: Instant,
    solids: Vec<(Key, Solid)>,
    tolerance: f64,
    csg: Csg,
    state: Arc<JobState>,
}

#[derive(Default)]
struct JobState {
    started: AtomicBool,
    stop: AtomicBool,
}

impl JobState {
    fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct Done {
    body: BodyId,
    key: Key,
    request: u64,
    asked: Instant,
    result: Result<Mesh, Error>,
}

#[derive(Default)]
struct Entry {
    /// The recipe the document has now.
    wanted: Key,
    /// When the document asked for a recipe whose result is not shown yet.
    waiting_since: Option<Instant>,
    /// `wanted` could not be computed.
    failed: bool,
    shown: Option<Shown>,
    /// The request whose result is shown: an older one's never replaces it.
    shown_request: u64,
    /// The jobs asked for and not answered yet, by request.
    jobs: Vec<(u64, Arc<JobState>)>,
    recent: VecDeque<(Key, Arc<Mesh>)>,
}

impl Entry {
    fn stop_jobs(&self, stop: impl Fn(u64, &JobState) -> bool) {
        for (request, state) in &self.jobs {
            if stop(*request, state) {
                state.stop();
            }
        }
    }

    fn show(&mut self, key: Key, mesh: Arc<Mesh>, (request, asked): (u64, Instant), generation: u64) {
        if key == self.wanted {
            self.waiting_since = None;
        }
        self.shown = Some(Shown {
            mesh,
            generation,
            asked,
            key,
        });
        self.shown_request = request;
        // Their results would be older than this one.
        self.stop_jobs(|older, _| older < request);
    }
}

impl Derived {
    /// `notify` is called on a worker thread whenever a result is ready to
    /// be taken with [`Derived::receive`].
    pub fn new(notify: impl Fn() + Send + Sync + 'static) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::default(),
            work: Condvar::new(),
            solids: Mutex::default(),
            notify: Box::new(notify),
        });
        let (sender, done) = channel();
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let workers = (0..(threads - 1).clamp(1, 3))
            .map(|_| {
                let shared = shared.clone();
                let sender = sender.clone();
                std::thread::spawn(move || shared.run(&sender))
            })
            .collect();
        Self {
            shared,
            done,
            workers,
            bodies: HashMap::new(),
            next_generation: 0,
            next_request: 1,
        }
    }

    /// The mesh to draw for top boolean `id`: its newest result, which may
    /// be of an older recipe while the current one is computed.
    pub fn shown(&self, id: BodyId) -> Option<&Shown> {
        self.bodies.get(&id)?.shown.as_ref()
    }

    /// Forgets every body's meshes and stops what runs: the bodies of
    /// another document follow, whose ids may name other recipes.
    pub fn reset(&mut self) {
        for entry in self.bodies.values() {
            entry.stop_jobs(|_, _| true);
        }
        self.bodies.clear();
        self.shared.queue.lock().unwrap().jobs.clear();
        self.shared.solids.lock().unwrap().clear();
    }

    /// The mesh of top boolean `id` for the recipe it has now, once it is
    /// computed.
    pub fn current(&self, id: BodyId) -> Option<&Arc<Mesh>> {
        let entry = self.bodies.get(&id)?;
        let shown = entry.shown.as_ref().filter(|shown| shown.key == entry.wanted)?;
        Some(&shown.mesh)
    }

    /// How many faces, edges and vertices body `id` has: its shape's, or
    /// for a boolean, its operands' faces and its shown mesh's edges and
    /// vertices. `None` when there is no such body.
    pub fn element_counts(&self, doc: &Document, id: BodyId) -> Option<[u32; 3]> {
        Some(match &doc.body(id)?.recipe {
            Recipe::Solid(solid) => solid.source.element_counts(),
            Recipe::Boolean { .. } => {
                let shown = self.shown(id).map(|shown| &shown.mesh);
                let count = |n: Option<usize>| n.unwrap_or(0) as u32;
                [
                    doc.face_count(id),
                    count(shown.map(|mesh| mesh.edges.len())),
                    count(shown.map(|mesh| mesh.vertices.len())),
                ]
            }
        })
    }

    /// Whether the current recipe of a body could not be computed.
    pub fn failed(&self) -> bool {
        self.bodies.values().any(|entry| entry.failed)
    }

    /// Since when the oldest result still being computed was asked for.
    pub fn running_since(&self) -> Option<Instant> {
        self.bodies.values().filter_map(|entry| entry.waiting_since).min()
    }

    /// Asks for the meshes `doc` needs now, after a change to it. Returns
    /// whether a shown mesh changed at once (found among recent results, or
    /// gone with its body).
    pub fn update(&mut self, doc: &Document) -> bool {
        let tops: Vec<BodyId> = doc
            .tops()
            .filter(|body| matches!(body.recipe, Recipe::Boolean { .. }))
            .map(|body| body.id)
            .collect();
        let mut changed = false;
        self.bodies.retain(|id, entry| {
            let keep = tops.contains(id);
            if !keep {
                entry.stop_jobs(|_, _| true);
                changed |= entry.shown.is_some();
            }
            keep
        });
        let mut used: HashSet<Key> = HashSet::new();
        for id in tops {
            let (key, csg, solids) = recipe(doc, id);
            used.extend(solids.iter().map(|(key, _)| key.clone()));
            let entry = self.bodies.entry(id).or_default();
            if entry.wanted == key {
                continue;
            }
            let request = (self.next_request, Instant::now());
            self.next_request += 1;
            entry.wanted = key.clone();
            entry.failed = false;
            // A newer request keeps the start of the one it replaces: the
            // shown mesh is as old as that.
            entry.waiting_since.get_or_insert(request.1);
            if let Some(shown) = entry.shown.as_ref().filter(|shown| shown.key == key) {
                let (mesh, generation) = (shown.mesh.clone(), shown.generation);
                entry.show(key, mesh, request, generation);
                continue;
            }
            if let Some((_, mesh)) = entry.recent.iter().find(|(k, _)| *k == key) {
                let mesh = mesh.clone();
                entry.show(key, mesh, request, self.next_generation);
                self.next_generation += 1;
                changed = true;
                continue;
            }
            // Stopped before they start, they never answer.
            entry.stop_jobs(|_, state| !state.started.load(Ordering::Relaxed));
            entry.jobs.retain(|(_, state)| state.started.load(Ordering::Relaxed));
            let state = Arc::new(JobState::default());
            entry.jobs.push((request.0, state.clone()));
            let job = Job {
                body: id,
                key,
                request: request.0,
                asked: request.1,
                solids,
                tolerance: doc.tolerance(),
                csg,
                state,
            };
            self.shared.queue.lock().unwrap().jobs.push_back(job);
            self.shared.work.notify_one();
        }
        self.shared.solids.lock().unwrap().retain(|key, _| used.contains(key));
        changed
    }

    /// Takes the results that are ready. Returns whether a shown mesh changed.
    pub fn receive(&mut self) -> bool {
        let mut changed = false;
        while let Ok(done) = self.done.try_recv() {
            changed |= self.accept(done);
        }
        changed
    }

    /// Waits until every requested result is ready, and takes them.
    #[cfg(test)]
    pub fn wait(&mut self) {
        while self.running_since().is_some() {
            let done = self.done.recv().expect("the workers live as long as `Derived`");
            self.accept(done);
        }
    }

    fn accept(&mut self, done: Done) -> bool {
        let Some(entry) = self.bodies.get_mut(&done.body) else {
            return false;
        };
        entry.jobs.retain(|(request, _)| *request != done.request);
        match done.result {
            Ok(mesh) => {
                let mesh = Arc::new(mesh);
                if entry.recent.len() == RECENT {
                    entry.recent.pop_front();
                }
                entry.recent.push_back((done.key.clone(), mesh.clone()));
                if done.request < entry.shown_request {
                    return false;
                }
                entry.show(done.key, mesh, (done.request, done.asked), self.next_generation);
                self.next_generation += 1;
                true
            }
            Err(Error::Stopped) => false,
            Err(Error::Unclassified) => {
                if done.key == entry.wanted {
                    entry.failed = true;
                    entry.waiting_since = None;
                }
                false
            }
        }
    }
}

impl Drop for Derived {
    fn drop(&mut self) {
        self.shared.queue.lock().unwrap().closing = true;
        self.shared.work.notify_all();
        for worker in self.workers.drain(..) {
            worker.join().unwrap();
        }
    }
}

impl Shared {
    fn run(&self, done: &Sender<Done>) {
        loop {
            let job = {
                let mut queue = self.queue.lock().unwrap();
                loop {
                    if queue.closing {
                        return;
                    }
                    if let Some(job) = queue.jobs.pop_front() {
                        break job;
                    }
                    queue = self.work.wait(queue).unwrap();
                }
            };
            job.state.started.store(true, Ordering::Relaxed);
            if job.state.stop.load(Ordering::Relaxed) {
                continue;
            }
            let placed: Vec<Arc<Placed>> = job.solids.iter().map(|(key, solid)| self.placed(key, solid, job.tolerance)).collect();
            let operands: Vec<Operand> = placed
                .iter()
                .map(|p| Operand {
                    mesh: &p.mesh,
                    index: &p.index,
                })
                .collect();
            let result = evaluate(&operands, &job.csg, &job.state.stop);
            let sent = done.send(Done {
                body: job.body,
                key: job.key,
                request: job.request,
                asked: job.asked,
                result,
            });
            if sent.is_ok() {
                (self.notify)();
            }
        }
    }

    /// A solid in the world with its index, from the cache or made now.
    fn placed(&self, key: &Key, solid: &Solid, tolerance: f64) -> Arc<Placed> {
        if let Some(placed) = self.solids.lock().unwrap().get(key) {
            return placed.clone();
        }
        let mesh = solid.source.mesh(tolerance).placed(&solid.transform);
        let index = MeshIndex::new(&mesh);
        let placed = Arc::new(Placed { mesh, index });
        self.solids.lock().unwrap().insert(key.clone(), placed.clone());
        placed
    }
}

/// The recipe of top boolean `id` as a key, as an expression over its
/// solids, and the solids in the order of the expression's operands.
fn recipe(doc: &Document, id: BodyId) -> (Key, Csg, Vec<(Key, Solid)>) {
    fn build(doc: &Document, id: BodyId, key: &mut Key, solids: &mut Vec<(Key, Solid)>) -> Csg {
        match &doc.body(id).expect("a body of the recipe").recipe {
            Recipe::Solid(solid) => {
                let own = solid_key(solid, doc.tolerance());
                key.extend(&own);
                solids.push((own, solid.clone()));
                Csg::Operand(solids.len() - 1)
            }
            &Recipe::Boolean { op, operands } => {
                key.extend([1, op as u64]);
                let [a, b] = operands.map(|operand| build(doc, operand, key, solids));
                match op {
                    Op::Union => Csg::union(a, b),
                    Op::Difference => Csg::difference(a, b),
                    Op::Intersection => Csg::intersection(a, b),
                }
            }
        }
    }
    let (mut key, mut solids) = (Vec::new(), Vec::new());
    let csg = build(doc, id, &mut key, &mut solids);
    (key, csg, solids)
}

/// A solid's key: its shape and its mesh's tolerance, or its import, then
/// its transform.
fn solid_key(solid: &Solid, tolerance: f64) -> Key {
    let mut key = match &solid.source {
        Source::Shape(shape) => {
            let (kind, parameters) = shape.key();
            let mut key = vec![0, u64::from(kind)];
            key.extend(parameters);
            key.push(tolerance.to_bits());
            key
        }
        source => vec![2, source.mesh_id().expect("a fixed mesh")],
    };
    let t = &solid.transform;
    let numbers = [t.translation.to_array(), t.scale.to_array()].concat();
    let rotation = [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w];
    key.extend(numbers.iter().chain(&rotation).map(|x| x.to_bits()));
    key
}

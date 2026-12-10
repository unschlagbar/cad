//! Imports run on a thread each, because reading a file and building its
//! mesh takes seconds for a large one; the result comes back through the
//! event loop.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use crate::io::read_mesh;
use crate::kernel::Mesh;
use crate::kernel::import::{Report, import};

/// Faces of an import split where neighbouring triangles turn by more.
const FACE_ANGLE: f64 = 30.0 * std::f64::consts::PI / 180.0;

/// A file read and its mesh built, or why it could not be.
pub struct Imported {
    /// The file's name.
    pub name: String,
    pub result: Result<(Mesh, Report), String>,
}

pub struct Importer {
    /// The folder of the last file imported, where the file dialog opens.
    folder: PathBuf,
    sender: Sender<Imported>,
    done: Receiver<Imported>,
    /// The files being read, by name, with when each started.
    running: Vec<(String, Instant)>,
    notify: Arc<dyn Fn() + Send + Sync>,
}

impl Importer {
    /// `notify` is called on the import's thread once its result is ready.
    pub fn new(notify: impl Fn() + Send + Sync + 'static) -> Self {
        let (sender, done) = channel();
        Self {
            folder: std::env::current_dir().unwrap_or_default(),
            sender,
            done,
            running: Vec::new(),
            notify: Arc::new(notify),
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn start(&mut self, path: PathBuf) {
        if let Some(folder) = path.parent() {
            self.folder = folder.to_owned();
        }
        let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        self.running.push((name.clone(), Instant::now()));
        let sender = self.sender.clone();
        let notify = self.notify.clone();
        std::thread::spawn(move || {
            let result = read_mesh(&path)
                .map(|file| import(&file.points, &file.triangles, FACE_ANGLE))
                .map_err(|e| e.to_string());
            if sender.send(Imported { name, result }).is_ok() {
                notify();
            }
        });
    }

    /// The imports that are done, in the order they finished.
    pub fn receive(&mut self) -> Vec<Imported> {
        let done: Vec<Imported> = self.done.try_iter().collect();
        for imported in &done {
            if let Some(i) = self.running.iter().position(|(name, _)| *name == imported.name) {
                self.running.remove(i);
            }
        }
        done
    }

    /// The import running longest, and since when.
    pub fn running(&self) -> Option<(&str, Instant)> {
        self.running.first().map(|(name, since)| (name.as_str(), *since))
    }
}

/// What the status line says about a finished import.
pub fn summary(imported: &Imported) -> String {
    let name = &imported.name;
    let (mesh, report) = match &imported.result {
        Ok(result) => result,
        Err(reason) => return format!("{name} could not be imported: {reason}"),
    };
    let mut text = format!("Imported {name}: {} triangles, {} faces", mesh.triangles.len(), mesh.faces.len());
    let mut fixed = Vec::new();
    for (count, what) in [
        (report.dropped, "triangles dropped"),
        (report.flipped, "triangles turned"),
        (report.holes_closed, "holes closed"),
        (report.united, "crossing shells united"),
    ] {
        if count > 0 {
            fixed.push(format!("{count} {what}"));
        }
    }
    if !fixed.is_empty() {
        text += &format!(" ({})", fixed.join(", "));
    }
    if !report.solid() {
        let mut problems = Vec::new();
        if report.open_edges > 0 {
            problems.push(format!("{} open edges", report.open_edges));
        }
        if report.non_manifold_edges > 0 {
            problems.push(format!("{} edges of more than two triangles", report.non_manifold_edges));
        }
        if report.non_orientable {
            problems.push("no consistent inside".to_string());
        }
        if report.crossings_left > 0 {
            problems.push(format!("{} pairs of triangles crossing", report.crossings_left));
        }
        text += &format!("; not a solid ({}), so booleans refuse it", problems.join(", "));
    }
    text
}

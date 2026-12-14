//! Files read and written beside the event loop: meshes imported, bodies
//! exported as STL, and projects saved and opened, each on a thread of its
//! own, because a large one takes seconds.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use super::jobs::Jobs;
use crate::doc::{BodyId, Derived, Document, Feature, Mark, Recipe};
use crate::io::{project, read_mesh, write_stl};
use crate::kernel::Mesh;
use crate::kernel::import::{Report, import};
use crate::kernel::soup::{Check, check, clean, rounding_unit, separate, untip, weld};
use crate::math::{Transform, Vec3};

/// Faces of an import split where neighbouring triangles turn by more.
pub(crate) const FACE_ANGLE: f64 = 30.0 * std::f64::consts::PI / 180.0;

/// A file read and its mesh built, or why it could not be.
pub struct Imported {
    /// The file's name.
    pub name: String,
    pub result: Result<(Mesh, Report), String>,
}

/// A file written: its name, and the triangles in it or why there are none.
pub struct Exported {
    pub name: String,
    pub result: Result<usize, String>,
}

/// A body to export: its mesh, and the transform that places it in the
/// world (none for a mesh there already).
pub struct ExportBody {
    name: String,
    mesh: Arc<Mesh>,
    transform: Option<Transform>,
}

/// A project saved or opened: its file, and the document read from it.
pub struct Project<T> {
    pub name: String,
    pub result: Result<(PathBuf, T), String>,
}

pub struct Files {
    /// The folder of the last file read or written, where the file dialog opens.
    folder: PathBuf,
    imports: Jobs<Result<(Mesh, Report), String>>,
    exports: Jobs<Result<usize, String>>,
    saves: Jobs<Result<(PathBuf, Mark), String>>,
    opens: Jobs<Result<(PathBuf, Document), String>>,
}

impl Files {
    /// `notify` is called on a file's thread once its result is ready.
    pub fn new(notify: impl Fn() + Send + Sync + 'static) -> Self {
        let notify: Arc<dyn Fn() + Send + Sync> = Arc::new(notify);
        Self {
            folder: std::env::home_dir()
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_default(),
            imports: Jobs::new(notify.clone()),
            exports: Jobs::new(notify.clone()),
            saves: Jobs::new(notify.clone()),
            opens: Jobs::new(notify),
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn import(&mut self, path: PathBuf) {
        let name = self.remember(&path);
        self.imports.start(name, move || {
            read_mesh(&path)
                .map(|file| import(&file.points, &file.triangles, FACE_ANGLE))
                .map_err(|e| e.to_string())
        });
    }

    pub fn export(&mut self, path: PathBuf, bodies: Vec<ExportBody>) {
        let name = self.remember(&path);
        self.exports.start(name, move || write(&path, &bodies));
    }

    /// Saves `features` at `tolerance`, the first `rollback` evaluated, the
    /// document at history `mark`, as a project: through a file beside it,
    /// renamed over it once written, so a failed save keeps the old one.
    pub fn save(&mut self, path: PathBuf, mark: Mark, tolerance: f64, features: Vec<Feature>, rollback: usize) {
        let name = self.remember(&path);
        self.saves.start(name, move || {
            let mut part = path.clone().into_os_string();
            part.push(".part");
            let written = std::fs::write(&part, project::write(tolerance, &features, rollback)).and_then(|()| std::fs::rename(&part, &path));
            if written.is_err() {
                let _ = std::fs::remove_file(&part);
            }
            written.map(|()| (path, mark)).map_err(|e| e.to_string())
        });
    }

    pub fn open(&mut self, path: PathBuf) {
        let name = self.remember(&path);
        self.opens.start(name, move || {
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            let doc = project::read(&bytes).map_err(|e| e.to_string())?;
            Ok((path, doc))
        });
    }

    pub fn saved(&mut self) -> Vec<Project<Mark>> {
        let done = self.saves.receive().into_iter();
        done.map(|(name, result)| Project { name, result }).collect()
    }

    pub fn opened(&mut self) -> Vec<Project<Document>> {
        let done = self.opens.receive().into_iter();
        done.map(|(name, result)| Project { name, result }).collect()
    }

    /// The imports that are done, in the order they finished.
    pub fn imported(&mut self) -> Vec<Imported> {
        let done = self.imports.receive().into_iter();
        done.map(|(name, result)| Imported { name, result }).collect()
    }

    /// The exports that are done, in the order they finished.
    pub fn exported(&mut self) -> Vec<Exported> {
        let done = self.exports.receive().into_iter();
        done.map(|(name, result)| Exported { name, result }).collect()
    }

    pub fn saving(&self) -> bool {
        self.saves.running().is_some()
    }

    /// The file being read or written longest, as what is done to it, its
    /// name, and since when.
    pub fn running(&self) -> Option<(&'static str, &str, Instant)> {
        let running = [
            self.imports.running().map(|(name, since)| ("Importing", name, since)),
            self.exports.running().map(|(name, since)| ("Exporting", name, since)),
            self.saves.running().map(|(name, since)| ("Saving", name, since)),
            self.opens.running().map(|(name, since)| ("Opening", name, since)),
        ];
        running.into_iter().flatten().min_by_key(|(.., since)| *since)
    }

    /// Cancels every file being read or written; returns how many there
    /// were. A save that is cancelled may still be written.
    pub fn cancel(&mut self) -> usize {
        self.imports.cancel() + self.exports.cancel() + self.saves.cancel() + self.opens.cancel()
    }

    /// Opens the next dialog in `path`'s folder; returns its file name.
    fn remember(&mut self, path: &Path) -> String {
        if let Some(folder) = path.parent() {
            self.folder = folder.to_owned();
        }
        path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
    }
}

/// The bodies `ids` as they are in the world, to export; or which of them
/// has no result for its current recipe yet.
pub fn export_bodies(doc: &Document, derived: &Derived, ids: &[BodyId]) -> Result<Vec<ExportBody>, String> {
    let bodies = ids.iter().filter_map(|&id| doc.body(id));
    bodies
        .map(|body| {
            let (mesh, transform) = match &body.recipe {
                Recipe::Solid(solid) => (solid.source.mesh(doc.tolerance()), Some(solid.transform)),
                Recipe::Boolean { .. } => match derived.current(body.id) {
                    Some(mesh) => (mesh.clone(), None),
                    None => return Err(format!("{} has no result yet, so nothing was written", body.name())),
                },
            };
            let name = body.name().to_owned();
            Ok(ExportBody { name, mesh, transform })
        })
        .collect()
}

/// Writes the bodies to `path` as one binary STL, each checked to bound a
/// solid as it is written, in f32; returns the triangles written.
pub(crate) fn write(path: &Path, bodies: &[ExportBody]) -> Result<usize, String> {
    let mut points = Vec::new();
    let mut triangles = Vec::new();
    for body in bodies {
        let matrix = body.transform.map(|t| t.matrix());
        let written: Vec<Vec3> = body
            .mesh
            .points
            .iter()
            .map(|&p| {
                let p = matrix.map_or(p, |m| m.transform_point(p));
                Vec3::from(p.to_f32().map(f64::from))
            })
            .collect();
        // Rounding to f32 tips the flattest triangles through their neighbours.
        let mut flipped = body.mesh.triangles.clone();
        untip(&written, &mut flipped, rounding_unit(&written, f32::EPSILON as f64));
        let own: Vec<[u32; 3]> = flipped.iter().map(|t| t.points).collect();
        let (mut written, welded, ..) = weld(&written, &own);
        let own: Vec<[u32; 3]> = clean(&written, &welded).into_iter().map(|t| welded[t]).collect();
        // It also leaves triangles that lie within a step of each other crossing.
        separate(&mut written, &own, |x| {
            let x = x as f32;
            [x.next_down(), x.next_up()].map(f64::from)
        });
        let found = check(&written, &own);
        if !found.solid() {
            return Err(format!("{} is not a solid ({}), so nothing was written", body.name, problems(&found)));
        }
        let offset = points.len() as u32;
        triangles.extend(own.iter().map(|t| t.map(|p| p + offset)));
        points.extend(written);
    }
    let bytes = write_stl(triangles.iter().map(|t| t.map(|p| points[p as usize])));
    std::fs::write(path, bytes).map_err(|e| e.to_string())?;
    Ok(triangles.len())
}

fn problems(check: &Check) -> String {
    listed(&[
        (check.open_edges, "open edges"),
        (check.non_manifold_edges, "edges of more than two triangles"),
        (check.misoriented_edges, "edges between triangles facing apart"),
        (check.crossings, "pairs of triangles crossing"),
    ])
}

/// The counts that are not zero, each with what it counts.
fn listed(counts: &[(usize, &str)]) -> String {
    let listed: Vec<String> = counts.iter().filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} {what}")).collect();
    listed.join(", ")
}

/// What the status line says about a finished import.
pub fn import_summary(imported: &Imported) -> String {
    let name = &imported.name;
    let (mesh, report) = match &imported.result {
        Ok(result) => result,
        Err(reason) => return format!("{name} could not be imported: {reason}"),
    };
    let mut text = format!("Imported {name}: {} triangles, {} faces", mesh.triangles.len(), mesh.faces.len());
    let fixed = listed(&[
        (report.dropped, "triangles dropped"),
        (report.flipped, "triangles turned"),
        (report.holes_closed, "holes closed"),
        (report.united, "crossing shells united"),
    ]);
    if !fixed.is_empty() {
        text += &format!(" ({fixed})");
    }
    if !report.solid() {
        let mut problems = listed(&[
            (report.open_edges, "open edges"),
            (report.non_manifold_edges, "edges of more than two triangles"),
            (report.crossings_left, "pairs of triangles crossing"),
        ]);
        if report.non_orientable {
            if !problems.is_empty() {
                problems += ", ";
            }
            problems += "no consistent inside";
        }
        text += &format!("; not a solid ({problems}), so booleans refuse it");
    }
    text
}

/// What the status line says about a finished export.
pub fn export_summary(exported: &Exported) -> String {
    match &exported.result {
        Ok(triangles) => format!("Exported {}: {triangles} triangles", exported.name),
        Err(reason) => format!("{} was not exported: {reason}", exported.name),
    }
}

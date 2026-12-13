//! What a solid is made of: a parametric shape, a mesh read from a file,
//! or a sketch's region swept.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::kernel::import::Report;
use crate::kernel::sweep::{self, Origin};
use crate::kernel::{Mesh, Shape};
use crate::math::{Vec3, bounding_sphere};

/// A mesh read from a file. It never changes, and every body made from it
/// shares it, so commands and undo steps never copy it.
pub struct Import {
    /// Unique in the process, so recipe keys and GPU meshes can name it
    /// across documents.
    pub(super) id: u64,
    /// The file's name.
    pub name: String,
    pub mesh: Arc<Mesh>,
    pub report: Report,
    /// A sphere around the mesh in its own coordinates.
    bounds: (Vec3, f64),
}

impl Import {
    pub(super) fn new(name: String, mesh: Mesh, report: Report) -> Self {
        Self {
            id: next_mesh_id(),
            bounds: mesh_bounds(&mesh),
            name,
            mesh: Arc::new(mesh),
            report,
        }
    }
}

/// A sketch's region swept, made by evaluating a feature: kept while its
/// inputs do not change, so recipe keys and GPU meshes stay.
pub struct Swept {
    /// Unique in the process, from the imports' counter.
    id: u64,
    /// The feature's kind.
    pub name: &'static str,
    pub mesh: Arc<Mesh>,
    /// Each face's origin, by index.
    pub origins: Vec<Origin>,
    bounds: (Vec3, f64),
}

impl Swept {
    pub(super) fn source(name: &'static str, swept: sweep::Swept) -> Source {
        Source::Swept(Arc::new(Self {
            id: next_mesh_id(),
            name,
            bounds: mesh_bounds(&swept.mesh),
            mesh: Arc::new(swept.mesh),
            origins: swept.origins,
        }))
    }
}

impl fmt::Debug for Swept {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Swept({}, {})", self.id, self.name)
    }
}

/// Ids of imports and sweeps, unique in the process.
fn next_mesh_id() -> u64 {
    static NEXT_ID: AtomicU64 = AtomicU64::new(0);
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

fn mesh_bounds(mesh: &Mesh) -> (Vec3, f64) {
    bounding_sphere(mesh.points.iter().map(|&p| (p, 0.0))).unwrap_or((Vec3::ZERO, 0.0))
}

impl fmt::Debug for Import {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Import({}, {:?})", self.id, self.name)
    }
}

#[derive(Clone, Debug)]
pub enum Source {
    Shape(Shape),
    Import(Arc<Import>),
    Swept(Arc<Swept>),
}

/// Imports and sweeps are equal when they are the same.
impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Source::Shape(a), Source::Shape(b)) => a == b,
            (Source::Import(a), Source::Import(b)) => Arc::ptr_eq(a, b),
            (Source::Swept(a), Source::Swept(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// A face's name: a shape's names its origin, an import's is its index, a
/// sweep's where it comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FaceName {
    Named(&'static str),
    Index(u32),
    Swept(Origin),
}

impl fmt::Display for FaceName {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            FaceName::Named(name) => write!(f, "{name}"),
            FaceName::Index(i) => write!(f, "{}", i + 1),
            FaceName::Swept(Origin::Start) => write!(f, "start cap"),
            FaceName::Swept(Origin::End) => write!(f, "end cap"),
            FaceName::Swept(Origin::Side(curve)) => write!(f, "side from curve {curve}"),
        }
    }
}

impl Source {
    pub fn shape(&self) -> Option<&Shape> {
        match self {
            Source::Shape(shape) => Some(shape),
            Source::Import(_) | Source::Swept(_) => None,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Source::Shape(shape) => shape.name(),
            Source::Import(import) => &import.name,
            Source::Swept(swept) => swept.name,
        }
    }

    /// The id of a mesh that never changes (an import's or a sweep's).
    pub fn mesh_id(&self) -> Option<u64> {
        match self {
            Source::Shape(_) => None,
            Source::Import(import) => Some(import.id),
            Source::Swept(swept) => Some(swept.id),
        }
    }

    /// Its mesh in its own coordinates, a shape's at `tolerance`.
    pub fn mesh(&self, tolerance: f64) -> Arc<Mesh> {
        match self {
            Source::Shape(shape) => Arc::new(shape.mesh(tolerance)),
            Source::Import(import) => import.mesh.clone(),
            Source::Swept(swept) => swept.mesh.clone(),
        }
    }

    /// How many faces, edges and vertices its mesh has.
    pub fn element_counts(&self) -> [u32; 3] {
        let counts = |mesh: &Mesh| [mesh.faces.len(), mesh.edges.len(), mesh.vertices.len()].map(|n| n as u32);
        match self {
            Source::Shape(shape) => shape.element_counts(),
            Source::Import(import) => counts(&import.mesh),
            Source::Swept(swept) => counts(&swept.mesh),
        }
    }

    pub fn face_name(&self, face: u32) -> FaceName {
        match self {
            Source::Shape(shape) => FaceName::Named(shape.face_names()[face as usize]),
            Source::Import(_) => FaceName::Index(face),
            Source::Swept(swept) => FaceName::Swept(swept.origins[face as usize]),
        }
    }

    /// The index of a sweep's face from `origin`.
    pub fn swept_face(&self, origin: Origin) -> Option<usize> {
        match self {
            Source::Swept(swept) => swept.origins.iter().position(|&o| o == origin),
            _ => None,
        }
    }

    /// A sphere around its mesh in its own coordinates.
    pub fn bounds(&self) -> (Vec3, f64) {
        match self {
            Source::Shape(shape) => (Vec3::ZERO, shape.bounding_radius()),
            Source::Import(import) => import.bounds,
            Source::Swept(swept) => swept.bounds,
        }
    }

    /// Whether booleans can take it: a shape or a sweep always, an import
    /// when it bounds a solid (`Report::solid`).
    pub fn solid(&self) -> bool {
        match self {
            Source::Shape(_) | Source::Swept(_) => true,
            Source::Import(import) => import.report.solid(),
        }
    }
}

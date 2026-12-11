//! What a solid is made of: a parametric shape, or a mesh read from a file.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::kernel::import::Report;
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
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let points = mesh.points.iter().map(|&p| (p, 0.0));
        let bounds = bounding_sphere(points).unwrap_or((Vec3::ZERO, 0.0));
        Self {
            id,
            name,
            mesh: Arc::new(mesh),
            report,
            bounds,
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }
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
}

/// Imports are equal when they are the same import.
impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Source::Shape(a), Source::Shape(b)) => a == b,
            (Source::Import(a), Source::Import(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// A face's name: a shape's names its origin, an import's is its index.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FaceName {
    Named(&'static str),
    Index(u32),
}

impl fmt::Display for FaceName {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            FaceName::Named(name) => write!(f, "{name}"),
            FaceName::Index(i) => write!(f, "{}", i + 1),
        }
    }
}

impl Source {
    pub fn shape(&self) -> Option<&Shape> {
        match self {
            Source::Shape(shape) => Some(shape),
            Source::Import(_) => None,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Source::Shape(shape) => shape.name(),
            Source::Import(import) => &import.name,
        }
    }

    /// Its mesh in its own coordinates, a shape's at `tolerance`.
    pub fn mesh(&self, tolerance: f64) -> Arc<Mesh> {
        match self {
            Source::Shape(shape) => Arc::new(shape.mesh(tolerance)),
            Source::Import(import) => import.mesh.clone(),
        }
    }

    /// How many faces, edges and vertices its mesh has.
    pub fn element_counts(&self) -> [u32; 3] {
        match self {
            Source::Shape(shape) => shape.element_counts(),
            Source::Import(import) => {
                let mesh = &import.mesh;
                [mesh.faces.len(), mesh.edges.len(), mesh.vertices.len()].map(|n| n as u32)
            }
        }
    }

    pub fn face_name(&self, face: u32) -> FaceName {
        match self {
            Source::Shape(shape) => FaceName::Named(shape.face_names()[face as usize]),
            Source::Import(_) => FaceName::Index(face),
        }
    }

    /// A sphere around its mesh in its own coordinates.
    pub fn bounds(&self) -> (Vec3, f64) {
        match self {
            Source::Shape(shape) => (Vec3::ZERO, shape.bounding_radius()),
            Source::Import(import) => import.bounds,
        }
    }

    /// Whether booleans can take it: a shape always, an import when it
    /// bounds a solid (`Report::solid`).
    pub fn solid(&self) -> bool {
        match self {
            Source::Shape(_) => true,
            Source::Import(import) => import.report.solid(),
        }
    }
}

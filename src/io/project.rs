//! The project file: a document's bodies and its tolerance, without its
//! history. Binary, little endian (`iron_oxide::serial`): a magic and a
//! version, the tolerance, each imported mesh once (its name, report,
//! points, triangles and face surfaces, so face indices stay what they
//! were), then the bodies with their ids: a solid's shape or import and
//! transform, or a boolean's op and operands. Counts and string lengths are
//! u32 prefixes. Reading checks what a damaged file could break: numbers,
//! indices and the bodies' trees.

use std::collections::HashMap;
use std::io::Cursor;

use iron_oxide::serial::{PrefixedRead, PrefixedWrite, ReadFrom, WriteTo};

use super::Error;
use crate::doc::{Body, BodyId, Document, Op, Recipe, Solid, Source};
use crate::kernel::import::Report;
use crate::kernel::{Face, Mesh, Shape, Surface, Triangle};
use crate::math::{Quat, Transform, Vec3};

pub const EXTENSION: &str = "cad";
const MAGIC: [u8; 8] = *b"cad\0proj";
const VERSION: u32 = 1;

/// Whether `path` names a project file, by its extension.
pub fn is_project(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case(EXTENSION))
}

/// The bytes of a project of `bodies`, meshed at `tolerance`.
pub fn write(tolerance: f64, bodies: &[Body]) -> Vec<u8> {
    let mut out = Vec::new();
    let w = &mut out;
    put(w, MAGIC);
    put(w, VERSION);
    put(w, tolerance);
    // Each import once, by its id, in the order bodies first use it.
    let mut imports: Vec<&crate::doc::Import> = Vec::new();
    let mut index: HashMap<u64, u32> = HashMap::new();
    for body in bodies {
        if let Recipe::Solid(Solid { source: Source::Import(import), .. }) = &body.recipe
            && !index.contains_key(&import.id())
        {
            index.insert(import.id(), imports.len() as u32);
            imports.push(import);
        }
    }
    put(w, imports.len() as u32);
    for import in &imports {
        put_string(w, &import.name);
        put_report(w, &import.report);
        put_mesh(w, &import.mesh);
    }
    put(w, bodies.len() as u32);
    for body in bodies {
        put(w, body.id.0);
        match &body.recipe {
            Recipe::Solid(solid) => {
                put(w, 0u8);
                match &solid.source {
                    Source::Shape(shape) => {
                        put(w, 0u8);
                        put_shape(w, shape);
                    }
                    Source::Import(import) => {
                        put(w, 1u8);
                        put(w, index[&import.id()]);
                    }
                }
                let t = &solid.transform;
                put(w, t.translation.to_array());
                put(w, [t.rotation.w, t.rotation.x, t.rotation.y, t.rotation.z]);
                put(w, t.scale.to_array());
            }
            Recipe::Boolean { op, operands } => {
                put(w, 1u8);
                let op: u8 = match op {
                    Op::Union => 0,
                    Op::Difference => 1,
                    Op::Intersection => 2,
                };
                put(w, op);
                put(w, operands.map(|id| id.0));
            }
        }
    }
    out
}

/// The document a project's bytes hold, with no history.
pub fn read(bytes: &[u8]) -> Result<Document, Error> {
    let r = &mut Cursor::new(bytes);
    if get::<[u8; 8]>(r)? != MAGIC {
        return Err(broken("not a project file"));
    }
    let version: u32 = get(r)?;
    if version != VERSION {
        return Err(broken(&format!("version {version}, this program reads {VERSION}")));
    }
    let tolerance: f64 = get(r)?;
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(broken("the tolerance"));
    }
    let mut doc = Document::with_tolerance(tolerance);
    let count: u32 = get(r)?;
    let mut imports = Vec::new();
    for _ in 0..count {
        let name = String::read_prefixed_bound::<u32>(r, usize::MAX).map_err(|_| broken("a name"))?;
        let report = get_report(r)?;
        let mesh = get_mesh(r)?;
        imports.push(doc.import_source(name, mesh, report));
    }
    let count: u32 = get(r)?;
    let mut bodies = Vec::new();
    for _ in 0..count {
        let id = BodyId(get(r)?);
        let recipe = match get::<u8>(r)? {
            0 => {
                let source = match get::<u8>(r)? {
                    0 => Source::Shape(get_shape(r)?),
                    1 => {
                        let i: u32 = get(r)?;
                        imports.get(i as usize).cloned().ok_or_else(|| broken("an import's index"))?
                    }
                    _ => return Err(broken("a solid's source")),
                };
                Recipe::Solid(Solid { source, transform: get_transform(r)? })
            }
            1 => {
                let op = match get::<u8>(r)? {
                    0 => Op::Union,
                    1 => Op::Difference,
                    2 => Op::Intersection,
                    _ => return Err(broken("a boolean's op")),
                };
                let operands = get::<[u64; 2]>(r)?.map(BodyId);
                Recipe::Boolean { op, operands }
            }
            _ => return Err(broken("a body's recipe")),
        };
        bodies.push(Body { id, recipe });
    }
    if (r.position() as usize) < bytes.len() {
        return Err(broken("bytes after the bodies"));
    }
    doc.restore_bodies(bodies).map_err(broken)?;
    Ok(doc)
}

fn broken(what: &str) -> Error {
    Error::Format(what.to_string())
}

/// Writing to memory cannot fail.
fn put(w: &mut Vec<u8>, value: impl WriteTo) {
    value.write(w).expect("writing to memory");
}

fn put_string(w: &mut Vec<u8>, text: &str) {
    text.write_prefixed_bound::<u32>(w, u32::MAX as usize).expect("writing to memory");
}

fn get<T: ReadFrom>(r: &mut Cursor<&[u8]>) -> Result<T, Error> {
    T::read(r).map_err(|_| broken("the file ends early"))
}

/// A run of `T`, its count first.
fn get_run<T: ReadFrom>(r: &mut Cursor<&[u8]>) -> Result<Vec<T>, Error> {
    Vec::read_prefixed_bound::<u32>(r, usize::MAX).map_err(|_| broken("the file ends early"))
}

fn get_vec3(r: &mut Cursor<&[u8]>) -> Result<Vec3, Error> {
    let v = get::<[f64; 3]>(r)?;
    match v.iter().all(|x| x.is_finite()) {
        true => Ok(Vec3::from(v)),
        false => Err(broken("a number that is not finite")),
    }
}

fn put_shape(w: &mut Vec<u8>, shape: &Shape) {
    match *shape {
        Shape::Box { size } => {
            put(w, 0u8);
            put(w, size.to_array());
        }
        Shape::Cylinder { radius, height } => {
            put(w, 1u8);
            put(w, [radius, height]);
        }
        Shape::Sphere { radius } => {
            put(w, 2u8);
            put(w, radius);
        }
    }
}

fn get_shape(r: &mut Cursor<&[u8]>) -> Result<Shape, Error> {
    let shape = match get::<u8>(r)? {
        0 => Shape::Box { size: get_vec3(r)? },
        1 => {
            let [radius, height] = get::<[f64; 2]>(r)?;
            Shape::Cylinder { radius, height }
        }
        2 => Shape::Sphere { radius: get(r)? },
        _ => return Err(broken("a shape")),
    };
    match shape.dimensions().iter().all(|d| d.is_finite() && *d > 0.0) {
        true => Ok(shape),
        false => Err(broken("a shape's dimensions")),
    }
}

fn get_transform(r: &mut Cursor<&[u8]>) -> Result<Transform, Error> {
    let translation = get_vec3(r)?;
    let [w, x, y, z] = get::<[f64; 4]>(r)?;
    // Kept bit for bit, so recipes compare equal to the saved ones.
    let length = (w * w + x * x + y * y + z * z).sqrt();
    // Written so that NaN fails too.
    let unit = (length - 1.0).abs() < 1e-6;
    if !unit {
        return Err(broken("a rotation"));
    }
    let rotation = Quat { w, x, y, z };
    let scale = get_vec3(r)?;
    if scale.to_array().iter().any(|&s| s < 0.001) {
        return Err(broken("a scale"));
    }
    Ok(Transform { translation, rotation, scale })
}

fn put_report(w: &mut Vec<u8>, report: &Report) {
    let counts = [
        report.welded,
        report.dropped,
        report.flipped,
        report.holes_closed,
        report.open_edges,
        report.non_manifold_edges,
        report.crossings,
        report.united,
        report.crossings_left,
    ];
    put(w, counts.map(|n| n as u64));
    put(w, report.non_orientable);
}

fn get_report(r: &mut Cursor<&[u8]>) -> Result<Report, Error> {
    let [welded, dropped, flipped, holes_closed, open_edges, non_manifold_edges, crossings, united, crossings_left] =
        get::<[u64; 9]>(r)?.map(|n| n as usize);
    Ok(Report {
        welded,
        dropped,
        flipped,
        holes_closed,
        open_edges,
        non_manifold_edges,
        non_orientable: get(r)?,
        crossings,
        united,
        crossings_left,
    })
}

fn put_mesh(w: &mut Vec<u8>, mesh: &Mesh) {
    put(w, mesh.points.len() as u32);
    for p in &mesh.points {
        put(w, p.to_array());
    }
    put(w, mesh.triangles.len() as u32);
    for t in &mesh.triangles {
        put(w, [t.points[0], t.points[1], t.points[2], t.face]);
    }
    put(w, mesh.faces.len() as u32);
    for face in &mesh.faces {
        match face.surface {
            Surface::Plane { origin, normal } => {
                put(w, 0u8);
                put(w, [origin, normal].map(Vec3::to_array));
            }
            Surface::Cylinder { origin, normals } => {
                put(w, 1u8);
                put(w, origin.to_array());
                put(w, normals.map(Vec3::to_array));
            }
            Surface::Sphere { center, normals } => {
                put(w, 2u8);
                put(w, center.to_array());
                put(w, normals.map(Vec3::to_array));
            }
            Surface::Freeform => put(w, 3u8),
            Surface::Cone { apex, normals, slope } => {
                put(w, 4u8);
                put(w, apex.to_array());
                put(w, normals.map(Vec3::to_array));
                put(w, slope);
            }
            Surface::Torus { center, normals, major } => {
                put(w, 5u8);
                put(w, center.to_array());
                put(w, normals.map(Vec3::to_array));
                put(w, major);
            }
        }
    }
}

fn get_mesh(r: &mut Cursor<&[u8]>) -> Result<Mesh, Error> {
    let points: Vec<[f64; 3]> = get_run(r)?;
    if points.iter().flatten().any(|x| !x.is_finite()) {
        return Err(broken("a point that is not finite"));
    }
    let points: Vec<Vec3> = points.into_iter().map(Vec3::from).collect();
    let triangles: Vec<[u32; 4]> = get_run(r)?;
    let count: u32 = get(r)?;
    let mut faces = Vec::new();
    for _ in 0..count {
        let axes = |r: &mut Cursor<&[u8]>| -> Result<(Vec3, [Vec3; 3]), Error> {
            Ok((get_vec3(r)?, [get_vec3(r)?, get_vec3(r)?, get_vec3(r)?]))
        };
        let size = |r: &mut Cursor<&[u8]>| -> Result<f64, Error> {
            let x: f64 = get(r)?;
            if x.is_finite() && x != 0.0 { Ok(x) } else { Err(broken("a surface's size")) }
        };
        let surface = match get::<u8>(r)? {
            0 => Surface::Plane { origin: get_vec3(r)?, normal: get_vec3(r)? },
            1 => {
                let (origin, normals) = axes(r)?;
                Surface::Cylinder { origin, normals }
            }
            2 => {
                let (center, normals) = axes(r)?;
                Surface::Sphere { center, normals }
            }
            3 => Surface::Freeform,
            4 => {
                let (apex, normals) = axes(r)?;
                Surface::Cone { apex, normals, slope: size(r)?.abs() }
            }
            5 => {
                let (center, normals) = axes(r)?;
                Surface::Torus { center, normals, major: size(r)? }
            }
            _ => return Err(broken("a face's surface")),
        };
        // An import's faces face out of it: their surfaces are never reversed.
        faces.push(Face::new(surface));
    }
    let (n, f) = (points.len() as u32, faces.len() as u32);
    let valid = |&[a, b, c, face]: &[u32; 4]| a < n && b < n && c < n && a != b && b != c && c != a && face < f;
    if !triangles.iter().all(valid) {
        return Err(broken("a triangle"));
    }
    let triangles = triangles.into_iter().map(|[a, b, c, face]| Triangle { points: [a, b, c], face }).collect();
    Ok(Mesh::new(points, triangles, faces))
}

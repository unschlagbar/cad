//! The project file: a document's features, its rollback marker and its
//! tolerance, without its history. Binary, little endian
//! (`iron_oxide::serial`, one impl per saved type): a magic and a version,
//! the tolerance, each imported mesh once (its name, report, points,
//! triangles and face surfaces, so face indices stay what they were), then
//! the features with their ids, each a kind tag and its fields, and the
//! rollback marker. Counts and string lengths are u32 prefixes. Reading
//! checks what a damaged file could break: numbers, indices and sketches.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::io::{self, Cursor};
use std::path::Path;

use iron_oxide::serial::{ReadFrom, ReadWith, WriteTo, WriteWith};

use super::Error;
use crate::doc::{
    BodyId, Combine, Document, Extrude, FaceKey, FaceRef, Feature, FeatureId, FeatureKind, Hole, Import, ModelRef, Op,
    Revolve, SketchFeature, SketchPlane, Solid, Source,
};
use crate::kernel::import::Report;
use crate::kernel::sweep::Origin;
use crate::kernel::{Face, Mesh, Shape, Surface, Triangle};
use crate::math::{Quat, Transform, Vec3};
use crate::sketch::{Constraint, ConstraintId, Entity, EntityId, Sketch};

pub const EXTENSION: &str = "cad";
const MAGIC: [u8; 8] = *b"cad\0proj";
const VERSION: u32 = 2;

/// Whether `path` names a project file, by its extension.
pub fn is_project(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case(EXTENSION))
}

/// The bytes of a project of `features`, the first `rollback` evaluated,
/// meshed at `tolerance`.
pub fn write(tolerance: f64, features: &[Feature], rollback: usize) -> Vec<u8> {
    let mut out = Vec::new();
    Project { tolerance, features, rollback }.write(&mut out).expect("writing to memory");
    out
}

/// The document a project's bytes hold, with no history.
pub fn read(bytes: &[u8]) -> Result<Document, Error> {
    let r = &mut Cursor::new(bytes);
    let doc = Document::read(r).map_err(|e| {
        Error::Format(match e.kind() {
            io::ErrorKind::UnexpectedEof => "the file ends early".into(),
            _ => e.to_string(),
        })
    })?;
    match (r.position() as usize) < bytes.len() {
        true => Err(Error::Format("bytes after the features".into())),
        false => Ok(doc),
    }
}

fn broken(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

/// What a file saves of a document.
struct Project<'a> {
    tolerance: f64,
    features: &'a [Feature],
    rollback: usize,
}

impl WriteTo for Project<'_> {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        (MAGIC, VERSION).write(w)?;
        self.tolerance.write(w)?;
        // Each import once, by its id, in the order features first use it.
        let mut imports: Vec<&Import> = Vec::new();
        let mut index: HashMap<u64, u32> = HashMap::new();
        for feature in self.features {
            if let FeatureKind::Solid(Solid { source: source @ Source::Import(import), .. }) = &feature.kind
                && let Entry::Vacant(entry) = index.entry(source.mesh_id().expect("an import's id"))
            {
                entry.insert(imports.len() as u32);
                imports.push(import);
            }
        }
        (imports.len() as u32).write(w)?;
        for import in imports {
            import.name.write(w)?;
            import.report.write(w)?;
            import.mesh.write(w)?;
        }
        self.features.write_with(w, &index)?;
        (self.rollback as u32).write(w)
    }
}

impl ReadFrom for Document {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        if <[u8; 8]>::read(r)? != MAGIC {
            return Err(broken("not a project file"));
        }
        let version = u32::read(r)?;
        if version != VERSION {
            return Err(broken(&format!("version {version}, this program reads version {VERSION}")));
        }
        let tolerance = f64::read(r)?;
        if !(tolerance.is_finite() && tolerance > 0.0) {
            return Err(broken("the tolerance"));
        }
        let mut doc = Document::with_tolerance(tolerance);
        let mut imports = Vec::new();
        for _ in 0..u32::read(r)? {
            let (name, report) = <(String, Report)>::read(r)?;
            imports.push(doc.import_source(name, Mesh::read(r)?, report));
        }
        let features = Vec::read_with(r, imports.as_slice())?;
        let rollback = u32::read(r)? as usize;
        doc.restore_features(features, rollback).map_err(broken)?;
        Ok(doc)
    }
}

// Solids name their import by its place among the file's imports: writing takes
// the place of each mesh id, reading the imports in that order.

impl WriteWith<HashMap<u64, u32>> for Feature {
    fn write_with(&self, w: &mut impl io::Write, imports: &HashMap<u64, u32>) -> io::Result<()> {
        self.id.write(w)?;
        self.kind.write_with(w, imports)
    }
}

impl ReadWith<[Source]> for Feature {
    fn read_with(r: &mut Cursor<&[u8]>, imports: &[Source]) -> io::Result<Self> {
        Ok(Feature { id: FeatureId::read(r)?, kind: FeatureKind::read_with(r, imports)? })
    }
}

impl WriteWith<HashMap<u64, u32>> for FeatureKind {
    fn write_with(&self, w: &mut impl io::Write, imports: &HashMap<u64, u32>) -> io::Result<()> {
        match self {
            FeatureKind::Solid(solid) => {
                0u8.write(w)?;
                solid.write_with(w, imports)
            }
            FeatureKind::Sketch(SketchFeature { plane, sketch, references }) => {
                1u8.write(w)?;
                plane.write(w)?;
                sketch.write(w)?;
                references.write(w)
            }
            FeatureKind::Extrude(Extrude { sketch, regions, from, to, op, through }) => {
                2u8.write(w)?;
                sketch.write(w)?;
                regions.write(w)?;
                [*from, *to].write(w)?;
                op.write(w)?;
                through.write(w)
            }
            FeatureKind::Revolve(Revolve { sketch, regions, axis, angle, op }) => {
                3u8.write(w)?;
                sketch.write(w)?;
                regions.write(w)?;
                axis.write(w)?;
                angle.write(w)?;
                op.write(w)
            }
            FeatureKind::Boolean { op, target, tool } => {
                4u8.write(w)?;
                op.write(w)?;
                [*target, *tool].write(w)
            }
            FeatureKind::Hole { target, hole } => {
                5u8.write(w)?;
                target.write(w)?;
                hole.write(w)
            }
        }
    }
}

impl ReadWith<[Source]> for FeatureKind {
    fn read_with(r: &mut Cursor<&[u8]>, imports: &[Source]) -> io::Result<Self> {
        Ok(match u8::read(r)? {
            0 => FeatureKind::Solid(Solid::read_with(r, imports)?),
            1 => FeatureKind::Sketch(SketchFeature {
                plane: SketchPlane::read(r)?,
                sketch: Sketch::read(r)?,
                references: BTreeMap::read(r)?,
            }),
            2 => {
                let sketch = FeatureId::read(r)?;
                let regions = Vec::read(r)?;
                let Finite([from, to]) = Finite::read(r)?;
                let op = Combine::read(r)?;
                FeatureKind::Extrude(Extrude { sketch, regions, from, to, op, through: bool::read(r)? })
            }
            3 => {
                let sketch = FeatureId::read(r)?;
                let regions = Vec::read(r)?;
                let axis = EntityId::read(r)?;
                let Finite([angle]) = Finite::read(r)?;
                FeatureKind::Revolve(Revolve { sketch, regions, axis, angle, op: Combine::read(r)? })
            }
            4 => {
                let op = Op::read(r)?;
                let [target, tool] = <[BodyId; 2]>::read(r)?;
                FeatureKind::Boolean { op, target, tool }
            }
            5 => FeatureKind::Hole { target: BodyId::read(r)?, hole: Hole::read(r)? },
            _ => return Err(broken("a feature's kind")),
        })
    }
}

impl WriteWith<HashMap<u64, u32>> for Solid {
    fn write_with(&self, w: &mut impl io::Write, imports: &HashMap<u64, u32>) -> io::Result<()> {
        match &self.source {
            Source::Shape(shape) => {
                0u8.write(w)?;
                shape.write(w)?;
            }
            source => {
                1u8.write(w)?;
                imports[&source.mesh_id().expect("an import's id")].write(w)?;
            }
        }
        self.transform.write(w)
    }
}

impl ReadWith<[Source]> for Solid {
    fn read_with(r: &mut Cursor<&[u8]>, imports: &[Source]) -> io::Result<Self> {
        let source = match u8::read(r)? {
            0 => Source::Shape(Shape::read(r)?),
            1 => {
                let i = u32::read(r)?;
                imports.get(i as usize).cloned().ok_or_else(|| broken("an import's index"))?
            }
            _ => return Err(broken("a solid's source")),
        };
        Ok(Solid { source, transform: Transform::read(r)? })
    }
}

/// The ids, each as its number.
macro_rules! serial_ids {
    ($($id:ident),*) => {$(
        impl WriteTo for $id {
            fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
                self.0.write(w)
            }
        }

        impl ReadFrom for $id {
            fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
                ReadFrom::read(r).map($id)
            }
        }
    )*};
}

serial_ids!(FeatureId, BodyId, EntityId, ConstraintId);

/// Numbers that must be finite.
struct Finite<const N: usize>([f64; N]);

impl<const N: usize> ReadFrom for Finite<N> {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        let values = <[f64; N]>::read(r)?;
        match values.iter().all(|x| x.is_finite()) {
            true => Ok(Finite(values)),
            false => Err(broken("a number that is not finite")),
        }
    }
}

impl WriteTo for Vec3 {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        self.to_array().write(w)
    }
}

impl ReadFrom for Vec3 {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        let Finite(v) = Finite::<3>::read(r)?;
        Ok(v.into())
    }
}

impl WriteTo for Quat {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        [self.w, self.x, self.y, self.z].write(w)
    }
}

/// Kept bit for bit, so recipes compare equal to the saved ones.
impl ReadFrom for Quat {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        let [w, x, y, z] = <[f64; 4]>::read(r)?;
        let length = (w * w + x * x + y * y + z * z).sqrt();
        // Written so that NaN fails too.
        let unit = (length - 1.0).abs() < 1e-6;
        match unit {
            true => Ok(Quat { w, x, y, z }),
            false => Err(broken("a rotation")),
        }
    }
}

impl WriteTo for Transform {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        self.translation.write(w)?;
        self.rotation.write(w)?;
        self.scale.write(w)
    }
}

impl ReadFrom for Transform {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        let (translation, rotation) = ReadFrom::read(r)?;
        let scale = Vec3::read(r)?;
        match scale.iter().any(|s| s < 0.001) {
            true => Err(broken("a scale")),
            false => Ok(Transform { translation, rotation, scale }),
        }
    }
}

impl WriteTo for Shape {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        match *self {
            Shape::Box { size } => {
                0u8.write(w)?;
                size.write(w)
            }
            Shape::Cylinder { radius, height } => {
                1u8.write(w)?;
                [radius, height].write(w)
            }
            Shape::Sphere { radius } => {
                2u8.write(w)?;
                radius.write(w)
            }
        }
    }
}

impl ReadFrom for Shape {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        let shape = match u8::read(r)? {
            0 => Shape::Box { size: Vec3::read(r)? },
            1 => {
                let [radius, height] = <[f64; 2]>::read(r)?;
                Shape::Cylinder { radius, height }
            }
            2 => Shape::Sphere { radius: f64::read(r)? },
            _ => return Err(broken("a shape")),
        };
        let own = &shape.dimensions()[..shape.dimension_names().len()];
        match own.iter().all(|d| d.is_finite() && *d > 0.0) {
            true => Ok(shape),
            false => Err(broken("a shape's dimensions")),
        }
    }
}

impl WriteTo for Report {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        let counts = [
            self.welded,
            self.dropped,
            self.flipped,
            self.holes_closed,
            self.open_edges,
            self.non_manifold_edges,
            self.crossings,
            self.united,
            self.crossings_left,
        ];
        counts.map(|n| n as u64).write(w)?;
        self.non_orientable.write(w)
    }
}

impl ReadFrom for Report {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        let [welded, dropped, flipped, holes_closed, open_edges, non_manifold_edges, crossings, united, crossings_left] =
            <[u64; 9]>::read(r)?.map(|n| n as usize);
        Ok(Report {
            welded,
            dropped,
            flipped,
            holes_closed,
            open_edges,
            non_manifold_edges,
            non_orientable: bool::read(r)?,
            crossings,
            united,
            crossings_left,
        })
    }
}

/// An import's mesh: its points, triangles and faces.
impl WriteTo for Mesh {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        self.points.write(w)?;
        self.triangles.write(w)?;
        self.faces.write(w)
    }
}

impl ReadFrom for Mesh {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        let points = Vec::<Vec3>::read(r)?;
        let triangles = Vec::<Triangle>::read(r)?;
        let faces = Vec::<Face>::read(r)?;
        let (n, f) = (points.len() as u32, faces.len() as u32);
        let valid = |&Triangle { points: [a, b, c], face }: &Triangle| {
            a < n && b < n && c < n && a != b && b != c && c != a && face < f
        };
        match triangles.iter().all(valid) {
            true => Ok(Mesh::new(points, triangles, faces)),
            false => Err(broken("a triangle")),
        }
    }
}

impl WriteTo for Triangle {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        (self.points, self.face).write(w)
    }
}

impl ReadFrom for Triangle {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        let (points, face) = ReadFrom::read(r)?;
        Ok(Triangle { points, face })
    }
}

/// An import's faces face out of it: their surfaces are never reversed.
impl WriteTo for Face {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        self.surface.write(w)
    }
}

impl ReadFrom for Face {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        Surface::read(r).map(Face::new)
    }
}

impl WriteTo for Surface {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        match *self {
            Surface::Plane { origin, normal } => {
                0u8.write(w)?;
                (origin, normal).write(w)
            }
            Surface::Cylinder { origin, normals } => {
                1u8.write(w)?;
                (origin, normals).write(w)
            }
            Surface::Sphere { center, normals } => {
                2u8.write(w)?;
                (center, normals).write(w)
            }
            Surface::Freeform => 3u8.write(w),
            Surface::Cone { apex, normals, slope } => {
                4u8.write(w)?;
                (apex, normals).write(w)?;
                slope.write(w)
            }
            Surface::Torus { center, normals, major } => {
                5u8.write(w)?;
                (center, normals).write(w)?;
                major.write(w)
            }
        }
    }
}

impl ReadFrom for Surface {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        Ok(match u8::read(r)? {
            0 => {
                let (origin, normal) = ReadFrom::read(r)?;
                Surface::Plane { origin, normal }
            }
            1 => {
                let (origin, normals) = ReadFrom::read(r)?;
                Surface::Cylinder { origin, normals }
            }
            2 => {
                let (center, normals) = ReadFrom::read(r)?;
                Surface::Sphere { center, normals }
            }
            3 => Surface::Freeform,
            4 => {
                let (apex, normals) = ReadFrom::read(r)?;
                Surface::Cone { apex, normals, slope: Size::read(r)?.0.abs() }
            }
            5 => {
                let (center, normals) = ReadFrom::read(r)?;
                Surface::Torus { center, normals, major: Size::read(r)?.0 }
            }
            _ => return Err(broken("a face's surface")),
        })
    }
}

/// A surface's slope or radius: finite and not zero.
struct Size(f64);

impl ReadFrom for Size {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        let x = f64::read(r)?;
        match x.is_finite() && x != 0.0 {
            true => Ok(Size(x)),
            false => Err(broken("a surface's size")),
        }
    }
}

impl WriteTo for SketchPlane {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        match self {
            SketchPlane::Placed(frame) => {
                0u8.write(w)?;
                frame.write(w)
            }
            SketchPlane::OnFace { face, fallback } => {
                1u8.write(w)?;
                face.write(w)?;
                fallback.write(w)
            }
        }
    }
}

impl ReadFrom for SketchPlane {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        Ok(match u8::read(r)? {
            0 => SketchPlane::Placed(Transform::read(r)?),
            1 => SketchPlane::OnFace { face: FaceRef::read(r)?, fallback: Transform::read(r)? },
            _ => return Err(broken("a sketch's plane")),
        })
    }
}

/// A face by its stable name: its feature, its solid there, and its key.
impl WriteTo for FaceRef {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        self.feature.write(w)?;
        self.solid.write(w)?;
        self.face.write(w)
    }
}

impl ReadFrom for FaceRef {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        Ok(FaceRef { feature: FeatureId::read(r)?, solid: u32::read(r)?, face: FaceKey::read(r)? })
    }
}

/// A tag and a number.
impl WriteTo for FaceKey {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        let key: (u8, u32) = match *self {
            FaceKey::Index(i) => (0, i),
            FaceKey::Swept(Origin::Start) => (1, 0),
            FaceKey::Swept(Origin::End) => (2, 0),
            FaceKey::Swept(Origin::Side(curve)) => (3, curve),
        };
        key.write(w)
    }
}

impl ReadFrom for FaceKey {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        Ok(match <(u8, u32)>::read(r)? {
            (0, i) => FaceKey::Index(i),
            (1, _) => FaceKey::Swept(Origin::Start),
            (2, _) => FaceKey::Swept(Origin::End),
            (3, curve) => FaceKey::Swept(Origin::Side(curve)),
            _ => return Err(broken("a face's name")),
        })
    }
}

impl WriteTo for ModelRef {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        match self {
            ModelRef::Section(face) => {
                0u8.write(w)?;
                face.write(w)
            }
            ModelRef::Corner(a, b) => {
                1u8.write(w)?;
                a.write(w)?;
                b.write(w)
            }
        }
    }
}

impl ReadFrom for ModelRef {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        Ok(match u8::read(r)? {
            0 => ModelRef::Section(FaceRef::read(r)?),
            1 => ModelRef::Corner(FaceRef::read(r)?, FaceRef::read(r)?),
            _ => return Err(broken("a sketch's reference")),
        })
    }
}

impl WriteTo for Op {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        let tag: u8 = match self {
            Op::Union => 0,
            Op::Difference => 1,
            Op::Intersection => 2,
        };
        tag.write(w)
    }
}

impl ReadFrom for Op {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        match u8::read(r)? {
            0 => Ok(Op::Union),
            1 => Ok(Op::Difference),
            2 => Ok(Op::Intersection),
            _ => Err(broken("a boolean's op")),
        }
    }
}

impl WriteTo for Combine {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        match self {
            Combine::New => 0u8.write(w),
            Combine::With(op, target) => {
                1u8.write(w)?;
                op.write(w)?;
                target.write(w)
            }
        }
    }
}

impl ReadFrom for Combine {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        match u8::read(r)? {
            0 => Ok(Combine::New),
            1 => Ok(Combine::With(Op::read(r)?, BodyId::read(r)?)),
            _ => Err(broken("a sweep's op")),
        }
    }
}

impl WriteTo for Hole {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        (self.at, self.normal).write(w)?;
        [self.diameter, self.depth].write(w)
    }
}

impl ReadFrom for Hole {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        let (at, normal): (Vec3, Vec3) = ReadFrom::read(r)?;
        let Finite([diameter, depth]) = Finite::read(r)?;
        match diameter > 0.0 && depth > 0.0 && (normal.length() - 1.0).abs() < 1e-6 {
            true => Ok(Hole { at, normal, diameter, depth }),
            false => Err(broken("a hole")),
        }
    }
}

/// A sketch: its next ids, its entities and its constraints, each with its
/// id, then the placed labels, each its dimension's id and its place in the
/// dimension's frame, the references' ids and the construction curves' ids.
impl WriteTo for Sketch {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        let (next_entity, next_constraint) = self.next_ids();
        [next_entity, next_constraint].write(w)?;
        self.entities().collect::<Vec<_>>().write(w)?;
        self.constraints().collect::<Vec<_>>().write(w)?;
        self.placed_labels().collect::<Vec<_>>().write(w)?;
        self.references().collect::<Vec<_>>().write(w)?;
        self.construction().collect::<Vec<_>>().write(w)
    }
}

impl ReadFrom for Sketch {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        let [next_entity, next_constraint] = <[u32; 2]>::read(r)?;
        let entities = Vec::read(r)?;
        let constraints = Vec::read(r)?;
        let labels = Vec::read(r)?;
        let references = Vec::read(r)?;
        let construction = Vec::read(r)?;
        Sketch::restore(entities, constraints, labels, references, construction, next_entity, next_constraint).map_err(broken)
    }
}

impl WriteTo for Entity {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        match *self {
            Entity::Point { at } => {
                0u8.write(w)?;
                at.write(w)
            }
            Entity::Line { start, end } => {
                1u8.write(w)?;
                [start, end].write(w)
            }
            Entity::Circle { center, radius } => {
                2u8.write(w)?;
                center.write(w)?;
                radius.write(w)
            }
            Entity::Arc { center, start, end } => {
                3u8.write(w)?;
                [center, start, end].write(w)
            }
        }
    }
}

impl ReadFrom for Entity {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        Ok(match u8::read(r)? {
            0 => Entity::Point { at: ReadFrom::read(r)? },
            1 => {
                let [start, end] = <[EntityId; 2]>::read(r)?;
                Entity::Line { start, end }
            }
            2 => Entity::Circle { center: EntityId::read(r)?, radius: f64::read(r)? },
            3 => {
                let [center, start, end] = <[EntityId; 3]>::read(r)?;
                Entity::Arc { center, start, end }
            }
            _ => return Err(broken("a sketch's entity")),
        })
    }
}

/// A tag, the entities, the value if it is a dimension, and whether a
/// tangent is inside.
impl WriteTo for Constraint {
    fn write(&self, w: &mut impl io::Write) -> io::Result<()> {
        use Constraint::*;
        let tag: u8 = match self {
            Coincident(..) => 0,
            PointOnLine(..) => 1,
            PointOnCurve(..) => 2,
            Horizontal(_) => 3,
            Vertical(_) => 4,
            Parallel(..) => 5,
            Perpendicular(..) => 6,
            Tangent { .. } => 7,
            Concentric(..) => 8,
            Equal(..) => 9,
            Symmetric { .. } => 10,
            Midpoint(..) => 11,
            Distance { .. } => 12,
            LineDistance { .. } => 13,
            Length { .. } => 14,
            Angle { .. } => 15,
            Radius { .. } => 16,
            Diameter { .. } => 17,
            AxisDistance { vertical: false, .. } => 18,
            AxisDistance { vertical: true, .. } => 19,
        };
        tag.write(w)?;
        for entity in self.entities().iter() {
            entity.write(w)?;
        }
        if let Some(value) = self.value() {
            value.write(w)?;
        }
        if let Tangent { inside, .. } = self {
            inside.write(w)?;
        }
        Ok(())
    }
}

impl ReadFrom for Constraint {
    fn read(r: &mut Cursor<&[u8]>) -> io::Result<Self> {
        use Constraint::*;
        let tag = u8::read(r)?;
        let count = match tag {
            3 | 4 | 14 | 16 | 17 => 1,
            10 => 3,
            0..=19 => 2,
            _ => return Err(broken("a sketch's constraint")),
        };
        let e: Vec<EntityId> = (0..count).map(|_| EntityId::read(r)).collect::<io::Result<_>>()?;
        let mut value = || Finite::read(r).map(|Finite([v])| v);
        Ok(match tag {
            0 => Coincident(e[0], e[1]),
            1 => PointOnLine(e[0], e[1]),
            2 => PointOnCurve(e[0], e[1]),
            3 => Horizontal(e[0]),
            4 => Vertical(e[0]),
            5 => Parallel(e[0], e[1]),
            6 => Perpendicular(e[0], e[1]),
            7 => Tangent { a: e[0], b: e[1], inside: bool::read(r)? },
            8 => Concentric(e[0], e[1]),
            9 => Equal(e[0], e[1]),
            10 => Symmetric { a: e[0], b: e[1], axis: e[2] },
            11 => Midpoint(e[0], e[1]),
            12 => Distance { a: e[0], b: e[1], value: value()? },
            13 => LineDistance { point: e[0], line: e[1], value: value()? },
            14 => Length { line: e[0], value: value()? },
            15 => Angle { a: e[0], b: e[1], value: value()? },
            16 => Radius { curve: e[0], value: value()? },
            17 => Diameter { curve: e[0], value: value()? },
            _ => AxisDistance { a: e[0], b: e[1], vertical: tag == 19, value: value()? },
        })
    }
}

//! The project file: a document's features, its rollback marker and its
//! tolerance, without its history. Binary, little endian
//! (`iron_oxide::serial`): a magic and a version, the tolerance, each
//! imported mesh once (its name, report, points, triangles and face
//! surfaces, so face indices stay what they were), then the features with
//! their ids, each a kind tag and its fields, and the rollback marker.
//! Counts and string lengths are u32 prefixes. Reading checks what a
//! damaged file could break: numbers, indices and sketches. Version 1 held
//! bodies (solids and booleans of them); it is read as the features that
//! make them; version 2 sketches have no placed labels, version 3 ones
//! no references, version 4 ones no construction curves.

use std::collections::{BTreeMap, HashMap};
use std::io::Cursor;

use iron_oxide::serial::{PrefixedRead, PrefixedWrite, ReadFrom, WriteTo};

use super::Error;
use crate::doc::{
    BodyId, Combine, Document, Extrude, FaceKey, FaceRef, Feature, FeatureId, FeatureKind, Hole, Op, Revolve,
    ModelRef, SketchFeature, SketchPlane, Solid, Source,
};
use crate::kernel::import::Report;
use crate::kernel::region::RegionName;
use crate::kernel::sweep::Origin;
use crate::kernel::{Face, Mesh, Shape, Surface, Triangle};
use crate::math::{Quat, Transform, Vec3};
use crate::sketch::{Constraint, ConstraintId, Entity, EntityId, Sketch};

pub const EXTENSION: &str = "cad";
const MAGIC: [u8; 8] = *b"cad\0proj";
const VERSION: u32 = 5;

/// Whether `path` names a project file, by its extension.
pub fn is_project(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case(EXTENSION))
}

/// The bytes of a project of `features`, the first `rollback` evaluated,
/// meshed at `tolerance`.
pub fn write(tolerance: f64, features: &[Feature], rollback: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let w = &mut out;
    put(w, MAGIC);
    put(w, VERSION);
    put(w, tolerance);
    // Each import once, by its id, in the order features first use it.
    let mut imports: Vec<&crate::doc::Import> = Vec::new();
    let mut index: HashMap<u64, u32> = HashMap::new();
    for feature in features {
        if let FeatureKind::Solid(Solid { source: source @ Source::Import(import), .. }) = &feature.kind {
            let id = source.mesh_id().expect("an import's id");
            if let std::collections::hash_map::Entry::Vacant(entry) = index.entry(id) {
                entry.insert(imports.len() as u32);
                imports.push(import);
            }
        }
    }
    put(w, imports.len() as u32);
    for import in &imports {
        put_string(w, &import.name);
        put_report(w, &import.report);
        put_mesh(w, &import.mesh);
    }
    put(w, features.len() as u32);
    for feature in features {
        put(w, feature.id.0);
        put_feature(w, &feature.kind, &index);
    }
    put(w, rollback as u32);
    out
}

fn put_feature(w: &mut Vec<u8>, kind: &FeatureKind, imports: &HashMap<u64, u32>) {
    match kind {
        FeatureKind::Solid(solid) => {
            put(w, 0u8);
            match &solid.source {
                Source::Shape(shape) => {
                    put(w, 0u8);
                    put_shape(w, shape);
                }
                source => {
                    put(w, 1u8);
                    put(w, imports[&source.mesh_id().expect("an import's id")]);
                }
            }
            put_transform(w, &solid.transform);
        }
        FeatureKind::Sketch(SketchFeature { plane, sketch, references }) => {
            put(w, 1u8);
            match plane {
                SketchPlane::Placed(frame) => {
                    put(w, 0u8);
                    put_transform(w, frame);
                }
                SketchPlane::OnFace { face, fallback } => {
                    put(w, 1u8);
                    put_face(w, face);
                    put_transform(w, fallback);
                }
            }
            put_sketch(w, sketch);
            put(w, references.len() as u32);
            for (id, model) in references {
                put(w, id.0);
                match model {
                    ModelRef::Section(face) => {
                        put(w, 0u8);
                        put_face(w, face);
                    }
                    ModelRef::Corner(a, b) => {
                        put(w, 1u8);
                        put_face(w, a);
                        put_face(w, b);
                    }
                }
            }
        }
        FeatureKind::Extrude(Extrude { sketch, regions, from, to, op }) => {
            put(w, 2u8);
            put(w, sketch.0);
            put_regions(w, regions);
            put(w, [*from, *to]);
            put_combine(w, *op);
        }
        FeatureKind::Revolve(Revolve { sketch, regions, axis, angle, op }) => {
            put(w, 3u8);
            put(w, sketch.0);
            put_regions(w, regions);
            put(w, axis.0);
            put(w, *angle);
            put_combine(w, *op);
        }
        FeatureKind::Boolean { op, target, tool } => {
            put(w, 4u8);
            put(w, op_tag(*op));
            put(w, [target.0, tool.0]);
        }
        FeatureKind::Hole { target, hole } => {
            put(w, 5u8);
            put(w, target.0);
            put(w, [hole.at.to_array(), hole.normal.to_array()]);
            put(w, [hole.diameter, hole.depth]);
        }
    }
}

fn put_transform(w: &mut Vec<u8>, t: &Transform) {
    put(w, t.translation.to_array());
    put(w, [t.rotation.w, t.rotation.x, t.rotation.y, t.rotation.z]);
    put(w, t.scale.to_array());
}

/// Each region's name: its curves' tags, each with whether it runs it forward.
fn put_regions(w: &mut Vec<u8>, regions: &[RegionName]) {
    put(w, regions.len() as u32);
    for name in regions {
        put(w, name.len() as u32);
        for &(tag, forward) in name {
            put(w, tag);
            put(w, u8::from(forward));
        }
    }
}

fn put_combine(w: &mut Vec<u8>, op: Combine) {
    match op {
        Combine::New => put(w, 0u8),
        Combine::With(op, target) => {
            put(w, 1u8);
            put(w, op_tag(op));
            put(w, target.0);
        }
    }
}

/// A face by its stable name: its feature, its solid there, and its key
/// as a tag and a number.
fn put_face(w: &mut Vec<u8>, face: &FaceRef) {
    put(w, face.feature.0);
    put(w, face.solid);
    let (tag, number) = match face.face {
        FaceKey::Index(i) => (0u8, i),
        FaceKey::Swept(Origin::Start) => (1, 0),
        FaceKey::Swept(Origin::End) => (2, 0),
        FaceKey::Swept(Origin::Side(curve)) => (3, curve),
    };
    put(w, tag);
    put(w, number);
}

fn get_face(r: &mut Cursor<&[u8]>) -> Result<FaceRef, Error> {
    let feature = FeatureId(get(r)?);
    let solid: u32 = get(r)?;
    let face = match (get::<u8>(r)?, get::<u32>(r)?) {
        (0, i) => FaceKey::Index(i),
        (1, _) => FaceKey::Swept(Origin::Start),
        (2, _) => FaceKey::Swept(Origin::End),
        (3, curve) => FaceKey::Swept(Origin::Side(curve)),
        _ => return Err(broken("a face's name")),
    };
    Ok(FaceRef { feature, solid, face })
}

fn op_tag(op: Op) -> u8 {
    match op {
        Op::Union => 0,
        Op::Difference => 1,
        Op::Intersection => 2,
    }
}

/// A sketch: its next ids, its entities, then its constraints, each with
/// its id; a constraint as a tag, its entities, its value if it is a
/// dimension, and whether a tangent is inside; then the placed labels,
/// each its dimension's id and its place in the dimension's frame; then
/// the references' ids.
fn put_sketch(w: &mut Vec<u8>, sketch: &Sketch) {
    let (next_entity, next_constraint) = sketch.next_ids();
    put(w, [next_entity, next_constraint]);
    let entities: Vec<_> = sketch.entities().collect();
    put(w, entities.len() as u32);
    for (id, entity) in entities {
        put(w, id.0);
        match *entity {
            Entity::Point { at } => {
                put(w, 0u8);
                put(w, at);
            }
            Entity::Line { start, end } => {
                put(w, 1u8);
                put(w, [start.0, end.0]);
            }
            Entity::Circle { center, radius } => {
                put(w, 2u8);
                put(w, center.0);
                put(w, radius);
            }
            Entity::Arc { center, start, end } => {
                put(w, 3u8);
                put(w, [center.0, start.0, end.0]);
            }
        }
    }
    let constraints: Vec<_> = sketch.constraints().collect();
    put(w, constraints.len() as u32);
    for (id, constraint) in constraints {
        put(w, id.0);
        put(w, constraint_tag(constraint));
        constraint.entities().iter().for_each(|e| put(w, e.0));
        if let Some(value) = constraint.value() {
            put(w, value);
        }
        if let Constraint::Tangent { inside, .. } = constraint {
            put(w, u8::from(*inside));
        }
    }
    let labels: Vec<_> = sketch.placed_labels().collect();
    put(w, labels.len() as u32);
    for (id, at) in labels {
        put(w, id.0);
        put(w, at);
    }
    let references: Vec<_> = sketch.references().collect();
    put(w, references.len() as u32);
    references.iter().for_each(|id| put(w, id.0));
    let construction: Vec<_> = sketch.construction().collect();
    put(w, construction.len() as u32);
    construction.iter().for_each(|id| put(w, id.0));
}

fn constraint_tag(constraint: &Constraint) -> u8 {
    use Constraint::*;
    match constraint {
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
    }
}

/// The document a project's bytes hold, with no history.
pub fn read(bytes: &[u8]) -> Result<Document, Error> {
    let r = &mut Cursor::new(bytes);
    if get::<[u8; 8]>(r)? != MAGIC {
        return Err(broken("not a project file"));
    }
    let version: u32 = get(r)?;
    if !(1..=VERSION).contains(&version) {
        return Err(broken(&format!("version {version}, this program reads up to {VERSION}")));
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
    let (features, rollback) = match version {
        1 => {
            let features = version_1_features(r, &imports)?;
            let rollback = features.len();
            (features, rollback)
        }
        _ => {
            let count: u32 = get(r)?;
            let mut features = Vec::new();
            for _ in 0..count {
                let id = FeatureId(get(r)?);
                features.push(Feature { id, kind: get_feature(r, &imports, version)? });
            }
            (features, get::<u32>(r)? as usize)
        }
    };
    if (r.position() as usize) < bytes.len() {
        return Err(broken("bytes after the features"));
    }
    doc.restore_features(features, rollback).map_err(broken)?;
    Ok(doc)
}

/// A feature of a file of `version`: before 3, sketches have no labels,
/// before 4 no references, before 5 no construction curves.
fn get_feature(r: &mut Cursor<&[u8]>, imports: &[Source], version: u32) -> Result<FeatureKind, Error> {
    Ok(match get::<u8>(r)? {
        0 => FeatureKind::Solid(Solid { source: get_source(r, imports)?, transform: get_transform(r)? }),
        1 => {
            let plane = match get::<u8>(r)? {
                0 => SketchPlane::Placed(get_transform(r)?),
                1 => SketchPlane::OnFace { face: get_face(r)?, fallback: get_transform(r)? },
                _ => return Err(broken("a sketch's plane")),
            };
            let sketch = get_sketch(r, version)?;
            let mut references = BTreeMap::new();
            if version >= 4 {
                for _ in 0..get::<u32>(r)? {
                    let id = EntityId(get(r)?);
                    let model = match get::<u8>(r)? {
                        0 => ModelRef::Section(get_face(r)?),
                        1 => ModelRef::Corner(get_face(r)?, get_face(r)?),
                        _ => return Err(broken("a sketch's reference")),
                    };
                    references.insert(id, model);
                }
            }
            FeatureKind::Sketch(SketchFeature { plane, sketch, references })
        }
        2 => {
            let sketch = FeatureId(get(r)?);
            let regions = get_regions(r)?;
            let [from, to] = get_finite::<2>(r)?;
            FeatureKind::Extrude(Extrude { sketch, regions, from, to, op: get_combine(r)? })
        }
        3 => {
            let sketch = FeatureId(get(r)?);
            let regions = get_regions(r)?;
            let axis = EntityId(get(r)?);
            let [angle] = get_finite::<1>(r)?;
            FeatureKind::Revolve(Revolve { sketch, regions, axis, angle, op: get_combine(r)? })
        }
        4 => {
            let op = get_op(r)?;
            let [target, tool] = get::<[u64; 2]>(r)?.map(BodyId);
            FeatureKind::Boolean { op, target, tool }
        }
        5 => {
            let target = BodyId(get(r)?);
            let (at, normal) = (get_vec3(r)?, get_vec3(r)?);
            let [diameter, depth] = get_finite::<2>(r)?;
            if !(diameter > 0.0 && depth > 0.0 && (normal.length() - 1.0).abs() < 1e-6) {
                return Err(broken("a hole"));
            }
            FeatureKind::Hole { target, hole: Hole { at, normal, diameter, depth } }
        }
        _ => return Err(broken("a feature's kind")),
    })
}

fn get_source(r: &mut Cursor<&[u8]>, imports: &[Source]) -> Result<Source, Error> {
    match get::<u8>(r)? {
        0 => Ok(Source::Shape(get_shape(r)?)),
        1 => {
            let i: u32 = get(r)?;
            imports.get(i as usize).cloned().ok_or_else(|| broken("an import's index"))
        }
        _ => Err(broken("a solid's source")),
    }
}

fn get_finite<const N: usize>(r: &mut Cursor<&[u8]>) -> Result<[f64; N], Error> {
    let values: [f64; N] = get(r)?;
    match values.iter().all(|x| x.is_finite()) {
        true => Ok(values),
        false => Err(broken("a number that is not finite")),
    }
}

fn get_regions(r: &mut Cursor<&[u8]>) -> Result<Vec<RegionName>, Error> {
    let count: u32 = get(r)?;
    (0..count)
        .map(|_| {
            let count: u32 = get(r)?;
            (0..count).map(|_| Ok((get::<u32>(r)?, get::<u8>(r)? != 0))).collect()
        })
        .collect()
}

fn get_combine(r: &mut Cursor<&[u8]>) -> Result<Combine, Error> {
    match get::<u8>(r)? {
        0 => Ok(Combine::New),
        1 => Ok(Combine::With(get_op(r)?, BodyId(get(r)?))),
        _ => Err(broken("a sweep's op")),
    }
}

fn get_op(r: &mut Cursor<&[u8]>) -> Result<Op, Error> {
    match get::<u8>(r)? {
        0 => Ok(Op::Union),
        1 => Ok(Op::Difference),
        2 => Ok(Op::Intersection),
        _ => Err(broken("a boolean's op")),
    }
}

fn get_sketch(r: &mut Cursor<&[u8]>, version: u32) -> Result<Sketch, Error> {
    let [next_entity, next_constraint] = get::<[u32; 2]>(r)?;
    let count: u32 = get(r)?;
    let mut entities = Vec::new();
    for _ in 0..count {
        let id = EntityId(get(r)?);
        let entity = match get::<u8>(r)? {
            0 => Entity::Point { at: get::<[f64; 2]>(r)? },
            1 => {
                let [start, end] = get::<[u32; 2]>(r)?.map(EntityId);
                Entity::Line { start, end }
            }
            2 => Entity::Circle { center: EntityId(get(r)?), radius: get(r)? },
            3 => {
                let [center, start, end] = get::<[u32; 3]>(r)?.map(EntityId);
                Entity::Arc { center, start, end }
            }
            _ => return Err(broken("a sketch's entity")),
        };
        entities.push((id, entity));
    }
    let count: u32 = get(r)?;
    let mut constraints = Vec::new();
    for _ in 0..count {
        let id = ConstraintId(get(r)?);
        constraints.push((id, get_constraint(r)?));
    }
    let mut labels = Vec::new();
    if version >= 3 {
        for _ in 0..get::<u32>(r)? {
            labels.push((ConstraintId(get(r)?), get::<[f64; 2]>(r)?));
        }
    }
    let mut references = Vec::new();
    if version >= 4 {
        for _ in 0..get::<u32>(r)? {
            references.push(EntityId(get(r)?));
        }
    }
    let mut construction = Vec::new();
    if version >= 5 {
        for _ in 0..get::<u32>(r)? {
            construction.push(EntityId(get(r)?));
        }
    }
    Sketch::restore(entities, constraints, labels, references, construction, next_entity, next_constraint).map_err(broken)
}

fn get_constraint(r: &mut Cursor<&[u8]>) -> Result<Constraint, Error> {
    use Constraint::*;
    let tag: u8 = get(r)?;
    let count = match tag {
        3 | 4 | 14 | 16 | 17 => 1,
        10 => 3,
        0..=19 => 2,
        _ => return Err(broken("a sketch's constraint")),
    };
    let e: Vec<EntityId> = (0..count).map(|_| get::<u32>(r).map(EntityId)).collect::<Result<_, _>>()?;
    let mut value = || get_finite::<1>(r).map(|[v]| v);
    Ok(match tag {
        0 => Coincident(e[0], e[1]),
        1 => PointOnLine(e[0], e[1]),
        2 => PointOnCurve(e[0], e[1]),
        3 => Horizontal(e[0]),
        4 => Vertical(e[0]),
        5 => Parallel(e[0], e[1]),
        6 => Perpendicular(e[0], e[1]),
        7 => Tangent { a: e[0], b: e[1], inside: get::<u8>(r)? != 0 },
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

/// Version 1's bodies as the features that make them: a solid as a solid
/// feature with its id, a boolean as a boolean feature with its id on the
/// body its first operand is made from, after its operands. Fails unless
/// the bodies are trees: unique ids, each operand used once, no cycles.
fn version_1_features(r: &mut Cursor<&[u8]>, imports: &[Source]) -> Result<Vec<Feature>, Error> {
    enum Saved {
        Solid(Solid),
        Boolean(Op, [u64; 2]),
    }
    let count: u32 = get(r)?;
    let mut bodies: HashMap<u64, Saved> = HashMap::new();
    let mut order = Vec::new();
    for _ in 0..count {
        let id: u64 = get(r)?;
        let saved = match get::<u8>(r)? {
            0 => Saved::Solid(Solid { source: get_source(r, imports)?, transform: get_transform(r)? }),
            1 => Saved::Boolean(get_op(r)?, get(r)?),
            _ => return Err(broken("a body's recipe")),
        };
        if bodies.insert(id, saved).is_some() {
            return Err(broken("two bodies have the same id"));
        }
        order.push(id);
    }
    let mut used = HashMap::new();
    for (&id, saved) in &bodies {
        if let Saved::Boolean(_, operands) = saved {
            for operand in operands {
                if *operand == id || !bodies.contains_key(operand) || used.insert(*operand, id).is_some() {
                    return Err(broken("a boolean's operands are not bodies of its own"));
                }
            }
        }
    }
    // Each top body's tree, operands first; the body a tree makes is named
    // after the solid at the end of its first operands.
    fn add(id: u64, bodies: &HashMap<u64, Saved>, features: &mut Vec<Feature>, depth: usize) -> Result<BodyId, Error> {
        if depth > bodies.len() {
            return Err(broken("booleans use each other in a cycle"));
        }
        match &bodies[&id] {
            Saved::Solid(solid) => {
                features.push(Feature { id: FeatureId(id), kind: FeatureKind::Solid(solid.clone()) });
                Ok(BodyId(id))
            }
            Saved::Boolean(op, [a, b]) => {
                let target = add(*a, bodies, features, depth + 1)?;
                let tool = add(*b, bodies, features, depth + 1)?;
                features.push(Feature { id: FeatureId(id), kind: FeatureKind::Boolean { op: *op, target, tool } });
                Ok(target)
            }
        }
    }
    let mut features = Vec::new();
    for &id in order.iter().filter(|id| !used.contains_key(*id)) {
        add(id, &bodies, &mut features, 0)?;
    }
    if features.len() != bodies.len() {
        return Err(broken("booleans use each other in a cycle"));
    }
    Ok(features)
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
    let own = &shape.dimensions()[..shape.dimension_names().len()];
    match own.iter().all(|d| d.is_finite() && *d > 0.0) {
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

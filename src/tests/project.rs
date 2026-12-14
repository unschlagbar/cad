use std::f64::consts::PI;
use std::sync::Arc;

use crate::doc::{
    BodyId, Combine, Document, Extrude, Feature, FeatureKind, Hole, Op, Recipe, Revolve, SketchFeature, SketchPlane,
    Solid, Source,
};
use crate::io::project::{read, write};
use crate::kernel::Shape;
use crate::kernel::import::import;
use crate::math::{Quat, Transform, Vec3};
use crate::doc::ModelRef;
use crate::sketch::{Constraint, Reference, Sketch};

/// A box, an imported cylinder and a copy of it sharing its mesh, a
/// difference of the box and the import, a hole, and a sketch on the box's
/// top with a slot extruded from it and a ring revolved, the last rolled
/// back, at a tolerance of its own.
fn project() -> Document {
    let mut doc = Document::with_tolerance(0.02);
    let cylinder = Shape::Cylinder { radius: 0.4, height: 3.0 }.mesh(0.01);
    let triangles: Vec<[u32; 3]> = cylinder.triangles.iter().map(|t| t.points).collect();
    let (mesh, report) = import(&cylinder.points, &triangles, PI / 6.0);
    let pin = doc.new_import("pin.stl".into(), mesh, report);
    let rotation = Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), 0.3);
    let block = doc.new_solid(
        Shape::Box { size: Vec3::new(2.0, 1.0, 1.0) },
        Transform { translation: Vec3::new(0.5, 0.0, 0.0), rotation, scale: Vec3::new(1.0, 2.0, 1.0) },
    );
    let (pin_body, block_body) = (pin.id.body(), block.id.body());
    doc.commit(doc.adding(vec![pin, block]));
    let (copies, _) = doc.copies(&[pin_body]);
    doc.commit(doc.adding(copies));
    let difference = doc.combine(Op::Difference, [block_body, pin_body]).unwrap();
    doc.commit(doc.adding(vec![difference]));
    let hole = Hole { at: Vec3::new(1.0, 0.0, 0.5), normal: Vec3::Z, diameter: 0.2, depth: 2.0 };
    let hole = doc.new_hole(block_body, hole).unwrap();
    doc.commit(doc.adding(vec![hole]));

    let top = (0..doc.face_count(block_body))
        .filter_map(|f| doc.face_ref(block_body, f))
        .find(|r| r.feature.body() == block_body && r.face == crate::doc::FaceKey::Index(4))
        .unwrap();
    let mut sketch = Sketch::new();
    let [a, b] = [[0.1, 0.0], [0.3, 0.0]].map(|p| sketch.add_point(p));
    let line = sketch.add_line(a, b).unwrap();
    sketch.constrain(Constraint::Horizontal(line)).unwrap();
    let length = sketch.constrain(Constraint::Length { line, value: 0.25 }).unwrap();
    assert!(sketch.place_label(length, [0.2, 0.3]));
    let circle = sketch.add_circle(Sketch::ORIGIN, 0.1).unwrap();
    sketch.constrain(Constraint::Tangent { a: line, b: circle, inside: false }).unwrap();
    let ring = sketch.add_point([0.6, 0.6]);
    for vertical in [false, true] {
        sketch.constrain(sketch.axis_dimension(&[ring, Sketch::ORIGIN], vertical).unwrap()).unwrap();
    }
    let ring = sketch.add_circle(ring, 0.05).unwrap();
    assert!(sketch.toggle_construction(&[line]));
    let names: Vec<_> = sketch.profiles().iter().map(|r| r.name()).collect();
    // The block's +X face where it crosses the sketch's plane, with a point on it.
    let side = crate::doc::FaceRef { face: crate::doc::FaceKey::Index(0), ..top };
    let frame = doc.face_frame(block_body, 4).unwrap();
    let edge = doc.place_reference(&ModelRef::Section(side), frame, Reference::Line([0.0, 0.0], [0.0, 1.0])).unwrap();
    let edge = sketch.add_reference(edge);
    let on = sketch.add_point([0.0, 0.2]);
    sketch.constrain(Constraint::PointOnLine(on, edge)).unwrap();
    let plane = SketchPlane::OnFace { face: top, fallback: Transform::IDENTITY };
    let references = [(edge, ModelRef::Section(side))].into();
    let sketch = doc.new_feature(FeatureKind::Sketch(SketchFeature { plane, sketch, references }));
    let boss = Extrude {
        sketch: sketch.id,
        regions: vec![names.iter().find(|n| n[0].0 == circle.0).unwrap().clone()],
        from: 0.0,
        to: 0.3,
        op: Combine::With(Op::Union, block_body),
    };
    let boss = doc.new_feature(FeatureKind::Extrude(boss));
    let turned = Revolve {
        sketch: sketch.id,
        regions: vec![names.iter().find(|n| n[0].0 == ring.0).unwrap().clone()],
        axis: line,
        angle: -PI,
        op: Combine::New,
    };
    let turned = doc.new_feature(FeatureKind::Revolve(turned));
    doc.commit(doc.adding(vec![sketch, boss, turned]));
    doc.commit(crate::doc::Command::SetRollback(doc.features().len() - 1));
    assert!(doc.errors().is_empty(), "{:?}", doc.errors());
    doc
}

fn import_of(feature: &Feature) -> Option<&Arc<crate::doc::Import>> {
    match &feature.kind {
        FeatureKind::Solid(Solid { source: Source::Import(import), .. }) => Some(import),
        _ => None,
    }
}

fn saved(doc: &Document) -> Vec<u8> {
    write(doc.tolerance(), doc.features(), doc.rollback())
}

#[test]
fn a_project_reads_back_as_it_was_saved() {
    let doc = project();
    let back = read(&saved(&doc)).unwrap();
    assert_eq!(back.tolerance(), 0.02);
    assert!(!back.can_undo());
    assert_eq!(back.rollback(), doc.rollback());
    assert_eq!(back.features().len(), doc.features().len());
    for (a, b) in doc.features().iter().zip(back.features()) {
        match (import_of(a), import_of(b)) {
            (Some(x), Some(y)) => {
                assert_eq!(a.id, b.id);
                assert_eq!((&x.name, x.report), (&y.name, y.report));
                assert_eq!(x.mesh.points, y.mesh.points);
                assert_eq!(x.mesh.faces.len(), y.mesh.faces.len());
                assert_eq!(x.mesh.edges.len(), y.mesh.edges.len());
            }
            _ => assert_eq!(a, b),
        }
    }
    // It evaluates to the same bodies.
    assert!(back.errors().is_empty());
    let ids = |doc: &Document| doc.bodies().iter().map(|b| b.id).collect::<Vec<_>>();
    assert_eq!(ids(&back), ids(&doc));
    // The copy shares the import's mesh, as it did.
    let imports: Vec<_> = back.features().iter().filter_map(import_of).collect();
    assert_eq!(imports.len(), 2);
    assert!(Arc::ptr_eq(imports[0], imports[1]));
    // New ids follow the saved ones.
    let mut back = back;
    let next = back.new_solid(Shape::Sphere { radius: 1.0 }, Transform::IDENTITY);
    assert!(doc.features().iter().all(|f| f.id < next.id));
}

#[test]
fn a_file_that_is_not_a_project_is_refused() {
    let mut bytes = saved(&project());
    assert!(read(&bytes[..bytes.len() - 1]).is_err());
    bytes[0] = b'x';
    assert!(read(&bytes).is_err());
}

/// Version 1: the tolerance, no imports, then bodies (an id, 0 and a
/// shape's source, or 1 and a boolean's op and operands).
fn version_1(bodies: &[(u64, Option<(u8, [u64; 2])>)]) -> Vec<u8> {
    let mut bytes = b"cad\0proj".to_vec();
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(0.01f64.to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes.extend((bodies.len() as u32).to_le_bytes());
    for (id, boolean) in bodies {
        bytes.extend(id.to_le_bytes());
        match boolean {
            None => {
                bytes.extend([0, 0, 2]);
                bytes.extend(1.0f64.to_le_bytes());
                let transform = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
                transform.iter().for_each(|x: &f64| bytes.extend(x.to_le_bytes()));
            }
            Some((op, operands)) => {
                bytes.extend([1, *op]);
                operands.iter().for_each(|o| bytes.extend(o.to_le_bytes()));
            }
        }
    }
    bytes
}

#[test]
fn a_version_1_project_reads_as_the_features_of_its_bodies() {
    // The difference of a union and a sphere.
    let bytes = version_1(&[(0, None), (1, None), (2, None), (3, Some((0, [0, 1]))), (4, Some((1, [3, 2])))]);
    let doc = read(&bytes).map_err(|e| e.to_string()).unwrap();
    let kinds: Vec<_> = doc.features().iter().map(|f| (f.id.0, f.name())).collect();
    assert_eq!(kinds, [(0, "Add Sphere"), (1, "Add Sphere"), (3, "Union"), (2, "Add Sphere"), (4, "Difference")].map(|(i, n)| (i, n.to_string())));
    assert_eq!(doc.tops().map(|b| b.id).collect::<Vec<_>>(), [BodyId(0)]);
    assert!(matches!(doc.body(BodyId(0)).unwrap().recipe, Recipe::Boolean { op: Op::Difference, .. }));
    assert_eq!(doc.solids(BodyId(0)).len(), 3);
}

#[test]
fn version_1_booleans_in_a_cycle_are_refused() {
    let bytes = version_1(&[(0, None), (1, None), (10, Some((0, [11, 0]))), (11, Some((0, [10, 1])))]);
    assert!(read(&bytes).is_err());
}

/// A version 4 file has no list of construction curves.
#[test]
fn a_version_4_sketch_has_no_construction_curves() {
    let mut doc = Document::default();
    let mut sketch = Sketch::new();
    let a = sketch.add_point([1.0, 0.0]);
    sketch.add_line(Sketch::ORIGIN, a).unwrap();
    let plane = SketchPlane::Placed(Transform::IDENTITY);
    let feature = doc.new_feature(FeatureKind::Sketch(SketchFeature { plane, sketch, references: Default::default() }));
    doc.commit(doc.adding(vec![feature]));
    let mut bytes = saved(&doc);
    // At the end: the sketch's construction count, its feature's
    // references count and the rollback marker, 4 bytes each.
    let end = bytes.len();
    assert_eq!(bytes[end - 12..end - 8], [0; 4]);
    bytes.drain(end - 12..end - 8);
    bytes[8..12].copy_from_slice(&4u32.to_le_bytes());
    let back = read(&bytes).unwrap();
    assert_eq!(back.features(), doc.features());
}

/// Every byte changed in turn: reading answers, and never panics.
#[test]
fn a_damaged_project_never_panics() {
    let bytes = saved(&project());
    for i in 0..bytes.len() {
        let mut damaged = bytes.clone();
        damaged[i] ^= 0xa5;
        let _ = read(&damaged);
    }
}

#[test]
fn a_project_is_known_by_its_extension() {
    use crate::io::project::is_project;
    assert!(is_project(std::path::Path::new("a/part.cad")));
    assert!(is_project(std::path::Path::new("PART.CAD")));
    assert!(!is_project(std::path::Path::new("part.stl")));
}

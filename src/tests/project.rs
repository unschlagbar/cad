use std::f64::consts::PI;
use std::sync::Arc;

use crate::doc::{Body, BodyId, Command, Document, Op, Recipe, Source};
use crate::io::project::{read, write};
use crate::kernel::Shape;
use crate::kernel::import::import;
use crate::math::{Quat, Transform, Vec3};

/// A box, an imported cylinder and a copy of it sharing its mesh, and a
/// difference of the box and the import, at a tolerance of its own.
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
    doc.commit(Command::AddBodies(vec![pin.clone(), block.clone()]));
    let (copies, _) = doc.copies(&[pin.id]);
    doc.commit(Command::AddBodies(copies));
    let hole = doc.combine(Op::Difference, [block.id, pin.id]).unwrap();
    doc.commit(Command::AddBodies(vec![hole]));
    doc
}

fn import_of(body: &Body) -> &Arc<crate::doc::Import> {
    match &body.solid().unwrap().source {
        Source::Import(import) => import,
        Source::Shape(_) => panic!("not an import"),
    }
}

#[test]
fn a_project_reads_back_as_it_was_saved() {
    let doc = project();
    let bytes = write(doc.tolerance(), doc.bodies());
    let back = read(&bytes).unwrap();
    assert_eq!(back.tolerance(), 0.02);
    assert!(!back.can_undo());
    assert_eq!(back.bodies().len(), doc.bodies().len());
    for (a, b) in doc.bodies().iter().zip(back.bodies()) {
        assert_eq!(a.id, b.id);
        match (&a.recipe, &b.recipe) {
            (Recipe::Solid(a), Recipe::Solid(b)) => {
                assert_eq!(a.transform, b.transform);
                match (&a.source, &b.source) {
                    (Source::Shape(a), Source::Shape(b)) => assert_eq!(a, b),
                    (Source::Import(a), Source::Import(b)) => {
                        assert_eq!((&a.name, a.report), (&b.name, b.report));
                        assert_eq!(a.mesh.points, b.mesh.points);
                        assert_eq!(a.mesh.faces.len(), b.mesh.faces.len());
                        assert_eq!(a.mesh.edges.len(), b.mesh.edges.len());
                    }
                    _ => panic!("the source changed"),
                }
            }
            (a, b) => assert_eq!(a, b),
        }
    }
    // The copy shares the import's mesh, as it did.
    let imports: Vec<_> = back.bodies().iter().filter(|b| b.solid().is_some_and(|s| matches!(s.source, Source::Import(_)))).collect();
    assert_eq!(imports.len(), 2);
    assert!(Arc::ptr_eq(import_of(imports[0]), import_of(imports[1])));
    // New ids follow the saved ones.
    let mut back = back;
    let next = back.new_solid(Shape::Sphere { radius: 1.0 }, Transform::IDENTITY);
    assert!(doc.bodies().iter().all(|b| b.id < next.id));
}

#[test]
fn a_file_that_is_not_a_project_is_refused() {
    let doc = project();
    let mut bytes = write(doc.tolerance(), doc.bodies());
    assert!(read(&bytes[..bytes.len() - 1]).is_err());
    bytes[0] = b'x';
    assert!(read(&bytes).is_err());
}

#[test]
fn booleans_in_a_cycle_are_refused() {
    let mut doc = Document::empty();
    let a = doc.new_solid(Shape::Sphere { radius: 1.0 }, Transform::IDENTITY);
    let b = doc.new_solid(Shape::Sphere { radius: 1.0 }, Transform::IDENTITY);
    let [x, y] = [BodyId(10), BodyId(11)];
    let bodies = [
        a.clone(),
        b.clone(),
        Body { id: x, recipe: Recipe::Boolean { op: Op::Union, operands: [y, a.id] } },
        Body { id: y, recipe: Recipe::Boolean { op: Op::Union, operands: [x, b.id] } },
    ];
    assert!(read(&write(0.01, &bodies)).is_err());
}

/// Every byte changed in turn: reading answers, and never panics.
#[test]
fn a_damaged_project_never_panics() {
    let doc = project();
    let bytes = write(doc.tolerance(), doc.bodies());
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

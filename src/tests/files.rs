use std::f64::consts::PI;
use std::fs;

use crate::app::files::{export_bodies, write};
use crate::doc::{Command, Derived, Document, Feature, FeatureKind, Hole, Op};
use crate::io::{read_mesh, write_stl};
use crate::kernel::Shape;
use crate::kernel::import::import;
use crate::math::{Transform, Vec3};
use crate::tests::boolean::volume;

fn temp(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("cad_files_{name}_{}.stl", std::process::id()))
}

#[test]
fn an_export_reads_back_as_the_same_solid() {
    let mut doc = Document::default();
    let body = doc.new_solid(Shape::Box { size: Vec3::new(1.0, 2.0, 3.0) }, Transform::at(Vec3::new(5.0, 0.0, 0.0)));
    let id = body.id.body();
    doc.commit(doc.adding(vec![body]));
    let derived = Derived::new(|| {});
    let bodies = export_bodies(&doc, &derived, &[id]).unwrap();
    let path = temp("box");
    assert_eq!(write(&path, &bodies), Ok(12));
    let file = read_mesh(&path).unwrap();
    fs::remove_file(&path).unwrap();
    let (mesh, report) = import(&file.points, &file.triangles, PI / 6.0);
    assert!(report.solid());
    assert_eq!(mesh.faces.len(), 6);
    assert!(mesh.points.iter().all(|p| (4.5..=5.5).contains(&p.x)));
}

#[test]
fn a_body_that_is_not_a_solid_is_not_written() {
    let mut doc = Document::default();
    // Without its top cap: a hole of more sides than an import closes.
    let cylinder = Shape::Cylinder { radius: 5.0, height: 2.0 }.mesh(0.01);
    let top = |p: u32| cylinder.points[p as usize].z > 0.5;
    let triangles: Vec<[u32; 3]> = cylinder.triangles.iter().map(|t| t.points).filter(|t| !t.iter().all(|&p| top(p))).collect();
    let (mesh, report) = import(&cylinder.points, &triangles, PI / 6.0);
    assert!(!report.solid());
    let body = doc.new_import("open.stl".into(), mesh, report);
    let id = body.id.body();
    doc.commit(doc.adding(vec![body]));
    let bodies = export_bodies(&doc, &Derived::new(|| {}), &[id]).unwrap();
    let path = temp("open");
    let refused = write(&path, &bodies).unwrap_err();
    assert!(refused.contains("not a solid"), "{refused}");
    assert!(!path.exists());
}

#[test]
fn a_boolean_waits_for_its_result() {
    let mut doc = Document::default();
    let a = doc.new_solid(Shape::Box { size: Vec3::ONE }, Transform::IDENTITY);
    let b = doc.new_solid(Shape::Sphere { radius: 0.6 }, Transform::at(Vec3::ONE * 0.5));
    let ids = [a.id.body(), b.id.body()];
    doc.commit(doc.adding(vec![a, b]));
    let union = doc.combine(Op::Union, ids).unwrap();
    doc.commit(doc.adding(vec![union]));
    let union = ids[0];
    let mut derived = Derived::new(|| {});
    derived.update(&doc);
    assert!(export_bodies(&doc, &derived, &[union]).is_err());
    derived.wait();
    let bodies = export_bodies(&doc, &derived, &[union]).unwrap();
    let path = temp("union");
    let written = write(&path, &bodies);
    fs::remove_file(&path).unwrap();
    assert!(written.unwrap() > 0);
}

/// The M2 exit test without a window: an organic mesh read from STL, a
/// 5 mm hole along a slanted normal, dragged to 6 mm, exported and read
/// back as a solid.
#[test]
fn a_hole_through_an_imported_mesh_exports_as_a_solid() {
    // A stretched sphere stands in for the fingertip.
    let sphere = Shape::Sphere { radius: 10.0 }.mesh(0.005);
    let stretch = |p: Vec3| Vec3::new(p.x, p.y * 0.8, p.z * 1.8);
    let corners = (0..sphere.triangles.len() as u32).map(|t| sphere.corners(t).map(stretch));
    let source = temp("finger_in");
    fs::write(&source, write_stl(corners)).unwrap();
    let file = read_mesh(&source).unwrap();
    fs::remove_file(&source).unwrap();
    let (mesh, report) = import(&file.points, &file.triangles, PI / 6.0);
    assert!(report.solid());

    let at = stretch(Vec3::new(0.6, -0.5, 0.62).normalize() * 10.0);
    let face = mesh.triangles[0].face;
    let normal = mesh.face_normal(face, at).unwrap();
    let whole = volume(&mesh);
    let mut doc = Document::default();
    let target = doc.new_import("finger.stl".into(), mesh, report);
    let target_id = target.id.body();
    doc.commit(doc.adding(vec![target]));
    let hole = Hole {
        diameter: 5.0,
        ..Hole::through(at, normal, doc.bounding_sphere(target_id).unwrap())
    };
    let feature = doc.new_hole(target_id, hole).unwrap();
    let id = feature.id;
    let at = doc.features().len();
    doc.commit(doc.adding(vec![feature]));

    let mut derived = Derived::new(|| {});
    for step in 0..=10 {
        let wider = Hole {
            diameter: 5.0 + step as f64 * 0.1,
            ..hole
        };
        let kind = FeatureKind::Hole { target: target_id, hole: wider };
        assert!(doc.amend(Command::AddFeatures(vec![(at, Feature { id, kind })])));
        derived.update(&doc);
        derived.wait();
        assert!(!derived.failed(), "step {step}");
    }

    let bodies = export_bodies(&doc, &derived, &[target_id]).unwrap();
    let path = temp("finger_out");
    let written = write(&path, &bodies);
    assert!(written.as_ref().is_ok_and(|&n| n > 0), "{written:?}");
    let file = read_mesh(&path).unwrap();
    fs::remove_file(&path).unwrap();
    let (result, report) = import(&file.points, &file.triangles, PI / 6.0);
    assert!(report.solid(), "{report:?}");
    // Through a body at most 36 mm long: less than a 6 mm cylinder of that length.
    let removed = volume(&import(&file.points, &file.triangles, PI / 6.0).0);
    let cut = whole - removed;
    assert!(cut > 0.0 && cut < PI * 9.0 * 36.0, "{cut}");
    assert!(result.faces.len() > 1, "the hole's wall is a face of its own");
}

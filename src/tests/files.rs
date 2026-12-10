use std::f64::consts::PI;
use std::fs;

use crate::app::files::{export_bodies, write};
use crate::doc::{Derived, Document, Op};
use crate::io::read_mesh;
use crate::kernel::Shape;
use crate::kernel::import::import;
use crate::math::{Transform, Vec3};

fn temp(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("cad_files_{name}_{}.stl", std::process::id()))
}

#[test]
fn an_export_reads_back_as_the_same_solid() {
    let mut doc = Document::empty();
    let body = doc.new_solid(Shape::Box { size: Vec3::new(1.0, 2.0, 3.0) }, Transform::at(Vec3::new(5.0, 0.0, 0.0)));
    doc.commit(crate::doc::Command::AddBodies(vec![body.clone()]));
    let derived = Derived::new(|| {});
    let bodies = export_bodies(&doc, &derived, &[body.id]).unwrap();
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
    let mut doc = Document::empty();
    // Without its top cap: a hole of more sides than an import closes.
    let cylinder = Shape::Cylinder { radius: 5.0, height: 2.0 }.mesh(0.01);
    let top = |p: u32| cylinder.points[p as usize].z > 0.5;
    let triangles: Vec<[u32; 3]> = cylinder.triangles.iter().map(|t| t.points).filter(|t| !t.iter().all(|&p| top(p))).collect();
    let (mesh, report) = import(&cylinder.points, &triangles, PI / 6.0);
    assert!(!report.solid());
    let body = doc.new_import("open.stl".into(), mesh, report);
    doc.commit(crate::doc::Command::AddBodies(vec![body.clone()]));
    let bodies = export_bodies(&doc, &Derived::new(|| {}), &[body.id]).unwrap();
    let path = temp("open");
    let refused = write(&path, &bodies).unwrap_err();
    assert!(refused.contains("not a solid"), "{refused}");
    assert!(!path.exists());
}

#[test]
fn a_boolean_waits_for_its_result() {
    let mut doc = Document::empty();
    let a = doc.new_solid(Shape::Box { size: Vec3::ONE }, Transform::IDENTITY);
    let b = doc.new_solid(Shape::Sphere { radius: 0.6 }, Transform::at(Vec3::ONE * 0.5));
    doc.commit(crate::doc::Command::AddBodies(vec![a.clone(), b.clone()]));
    let union = doc.combine(Op::Union, [a.id, b.id]).unwrap();
    doc.commit(crate::doc::Command::AddBodies(vec![union.clone()]));
    let mut derived = Derived::new(|| {});
    derived.update(&doc);
    assert!(export_bodies(&doc, &derived, &[union.id]).is_err());
    derived.wait();
    let bodies = export_bodies(&doc, &derived, &[union.id]).unwrap();
    let path = temp("union");
    let written = write(&path, &bodies);
    fs::remove_file(&path).unwrap();
    assert!(written.unwrap() > 0);
}

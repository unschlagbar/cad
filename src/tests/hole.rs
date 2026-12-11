use crate::doc::{Command, Derived, Document, Hole};
use crate::kernel::Shape;
use crate::math::Vec3;
use crate::tests::boolean::volume;

#[test]
fn a_hole_goes_through_the_box_and_follows_its_diameter() {
    let mut doc = Document::default();
    let target = doc.bodies()[0].id;
    let bounds = doc.bounding_sphere(target).unwrap();
    let hole = Hole::through(Vec3::new(0.0, 0.0, 1.0), Vec3::Z, bounds);
    assert_eq!((hole.diameter, hole.depth), (0.5, 3.0));
    let bodies = doc.new_hole(target, &hole).unwrap();
    let ids = [bodies[0].id, bodies[1].id];
    assert!(doc.commit(Command::AddBodies(bodies)));
    assert_eq!(doc.history().last().unwrap().0.to_string(), "Hole");
    assert_eq!(doc.tops().map(|b| b.id).collect::<Vec<_>>(), [ids[1]]);
    assert!(doc.new_hole(target, &hole).is_none(), "an operand takes no hole");

    // The cylinder is a prism: its part inside the box is 2 of its height.
    let removed = |doc: &Document, hole: &Hole| {
        let solid = hole.cylinder();
        let Shape::Cylinder { height, .. } = *solid.source.shape().unwrap() else {
            panic!();
        };
        volume(&solid.source.mesh(doc.tolerance())) * 2.0 / height
    };
    let mut derived = Derived::new(|| {});
    derived.update(&doc);
    derived.wait();
    let shown = volume(&derived.shown(ids[1]).unwrap().mesh);
    assert!((shown - (8.0 - removed(&doc, &hole))).abs() < 1e-9);

    let wider = Hole { diameter: 1.0, ..hole };
    assert!(doc.amend(Command::AddBodies(wider.bodies(target, ids))));
    derived.update(&doc);
    derived.wait();
    let shown = volume(&derived.shown(ids[1]).unwrap().mesh);
    assert!((shown - (8.0 - removed(&doc, &wider))).abs() < 1e-9);

    assert!(doc.undo());
    assert_eq!(doc.tops().map(|b| b.id).collect::<Vec<_>>(), [target]);
    assert_eq!(doc.bodies().len(), 1);
}

#[test]
fn a_hole_runs_along_its_normal() {
    let normal = Vec3::new(1.0, -2.0, 0.5).normalize();
    let hole = Hole {
        at: Vec3::new(3.0, 1.0, -2.0),
        normal,
        diameter: 2.0,
        depth: 5.0,
    };
    let solid = hole.cylinder();
    let matrix = solid.transform.matrix();
    let Shape::Cylinder { radius, height } = *solid.source.shape().unwrap() else {
        panic!();
    };
    assert_eq!((radius, height), (1.0, 6.0));
    // The axis runs from a radius above the surface to the depth below it.
    let top = matrix.transform_point(Vec3::Z * (height / 2.0));
    let bottom = matrix.transform_point(Vec3::Z * (-height / 2.0));
    assert!((top - (hole.at + normal)).length() < 1e-12);
    assert!((bottom - (hole.at - normal * 5.0)).length() < 1e-12);
}

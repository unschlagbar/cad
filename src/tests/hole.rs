use crate::doc::{BodyId, Command, Derived, Document, Feature, FeatureId, FeatureKind, Hole};
use crate::kernel::Shape;
use crate::math::{Transform, Vec3};
use crate::tests::boolean::volume;

/// A document with a box of edge 2 on the origin.
fn with_box() -> Document {
    let mut doc = Document::default();
    let feature = doc.new_solid(Shape::Box { size: Vec3::ONE * 2.0 }, Transform::IDENTITY);
    doc.commit(doc.adding(vec![feature]));
    doc
}

/// The step that adds feature `id`, a hole in `target`, first.
fn hole_step(id: FeatureId, target: BodyId, hole: Hole) -> Command {
    Command::AddFeatures(vec![(1, Feature { id, kind: FeatureKind::Hole { target, hole } })])
}

#[test]
fn a_hole_goes_through_the_box_and_follows_its_diameter() {
    let mut doc = with_box();
    let target = doc.bodies()[0].id;
    let bounds = doc.bounding_sphere(target).unwrap();
    let hole = Hole::through(Vec3::new(0.0, 0.0, 1.0), Vec3::Z, bounds);
    assert_eq!((hole.diameter, hole.depth), (0.5, 3.0));
    let feature = doc.new_hole(target, hole).unwrap();
    let id = feature.id;
    assert!(doc.commit(doc.adding(vec![feature])));
    assert_eq!(doc.history().last().unwrap().0.to_string(), "Hole");
    assert_eq!(doc.tops().map(|b| b.id).collect::<Vec<_>>(), [target]);
    assert!(doc.new_hole(BodyId(99), hole).is_none(), "only a body takes a hole");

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
    let shown = volume(&derived.shown(target).unwrap().mesh);
    assert!((shown - (8.0 - removed(&doc, &hole))).abs() < 1e-9);

    let wider = Hole { diameter: 1.0, ..hole };
    assert!(doc.amend(hole_step(id, target, wider)));
    derived.update(&doc);
    derived.wait();
    let shown = volume(&derived.shown(target).unwrap().mesh);
    assert!((shown - (8.0 - removed(&doc, &wider))).abs() < 1e-9);

    assert!(doc.undo());
    assert_eq!(doc.tops().map(|b| b.id).collect::<Vec<_>>(), [target]);
    assert_eq!(doc.features().len(), 1);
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

/// A drag changes the hole faster than its results come: the ones already
/// computing still show, and the last one follows.
#[test]
fn a_drag_shows_results_while_it_runs() {
    let mut doc = with_box();
    let target = doc.bodies()[0].id;
    let hole = Hole::through(Vec3::new(0.0, 0.0, 1.0), Vec3::Z, doc.bounding_sphere(target).unwrap());
    let feature = doc.new_hole(target, hole).unwrap();
    let id = feature.id;
    doc.commit(doc.adding(vec![feature]));
    let mut derived = Derived::new(|| {});
    derived.update(&doc);
    derived.wait();
    let start = std::time::Instant::now();
    let (mut step, mut shown) = (0, 0);
    while start.elapsed().as_millis() < 300 {
        step += 1;
        let wider = Hole { diameter: 0.5 + step as f64 * 1e-4, ..hole };
        doc.amend(hole_step(id, target, wider));
        derived.update(&doc);
        std::thread::sleep(std::time::Duration::from_millis(1));
        shown += derived.receive() as u32;
    }
    assert!(shown >= 3, "{shown} results in {step} steps");
    derived.wait();
    let last = derived.shown(target).unwrap();
    assert!(std::sync::Arc::ptr_eq(&last.mesh, derived.current(target).unwrap()), "the last step's result");
}

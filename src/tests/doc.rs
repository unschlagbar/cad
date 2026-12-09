use crate::doc::{Body, BodyId, Command, Document};
use crate::kernel::Shape;
use crate::math::{Transform, Vec3};

fn sphere(radius: f64) -> Shape {
    Shape::Sphere { radius }
}

/// A document with one sphere, added as an undo step.
fn with_sphere() -> (Document, Body) {
    let mut doc = Document::empty();
    let body = doc.new_body(sphere(1.0), Transform::IDENTITY);
    doc.commit(Command::AddBodies(vec![body]));
    (doc, body)
}

fn moved(id: BodyId, x: f64) -> Command {
    Command::SetTransforms(vec![(id, Transform::at(Vec3::new(x, 0.0, 0.0)))])
}

fn x_of(doc: &Document, id: BodyId) -> f64 {
    doc.body(id).unwrap().transform.translation.x
}

#[test]
fn default_document_has_one_box_and_no_history() {
    let doc = Document::default();
    assert_eq!(doc.bodies().len(), 1);
    assert!(matches!(doc.bodies()[0].shape, Shape::Box { .. }));
    assert!(!doc.can_undo());
}

#[test]
fn add_undo_and_redo_keep_the_id() {
    let (mut doc, body) = with_sphere();
    assert_eq!(doc.bodies(), [body]);
    assert!(doc.undo());
    assert!(doc.bodies().is_empty());
    assert!(doc.redo());
    assert_eq!(doc.bodies(), [body]);
}

#[test]
fn ids_are_never_reused() {
    let (mut doc, first) = with_sphere();
    doc.undo();
    let second = doc.new_body(sphere(2.0), Transform::IDENTITY);
    assert_ne!(first.id, second.id);

    doc.commit(Command::AddBodies(vec![second]));
    doc.commit(Command::RemoveBodies(vec![second.id]));
    doc.undo();
    let third = doc.new_body(sphere(3.0), Transform::IDENTITY);
    assert!(third.id > second.id);
}

#[test]
fn bodies_stay_sorted_by_id() {
    let mut doc = Document::empty();
    let bodies: Vec<_> = (0..3)
        .map(|i| doc.new_body(sphere(1.0 + i as f64), Transform::IDENTITY))
        .collect();
    doc.commit(Command::AddBodies(bodies.clone()));
    doc.commit(Command::RemoveBodies(vec![bodies[1].id, bodies[0].id]));
    doc.undo();
    assert_eq!(doc.bodies(), bodies);
}

#[test]
fn previews_and_commit_are_one_undo_step() {
    let (mut doc, body) = with_sphere();
    for x in [1.0, 2.0, 3.0] {
        doc.preview(moved(body.id, x));
    }
    doc.commit(moved(body.id, 4.0));
    assert_eq!(x_of(&doc, body.id), 4.0);

    assert!(doc.undo());
    assert_eq!(x_of(&doc, body.id), 0.0);
    assert!(doc.redo());
    assert_eq!(x_of(&doc, body.id), 4.0);
}

#[test]
fn cancel_restores_the_state_before_the_preview() {
    let (mut doc, body) = with_sphere();
    doc.preview(moved(body.id, 7.0));
    doc.preview(moved(body.id, 8.0));
    assert!(doc.cancel());
    assert_eq!(x_of(&doc, body.id), 0.0);
    doc.undo();
    assert!(!doc.can_undo());
}

#[test]
fn unchanged_commit_records_nothing() {
    let (mut doc, body) = with_sphere();
    doc.preview(moved(body.id, 5.0));
    doc.commit(moved(body.id, 0.0));
    doc.commit(Command::SetShape(body.id, sphere(1.0)));
    doc.commit(Command::RemoveBodies(vec![BodyId(99)]));
    doc.commit(moved(BodyId(99), 1.0));
    assert_eq!(doc.history().count(), 1);
}

#[test]
fn set_shape_keeps_id_and_transform() {
    let (mut doc, body) = with_sphere();
    doc.commit(moved(body.id, 2.0));
    doc.commit(Command::SetShape(body.id, sphere(5.0)));
    let changed = doc.body(body.id).unwrap();
    assert_eq!(changed.shape, sphere(5.0));
    assert_eq!(changed.transform.translation.x, 2.0);
    doc.undo();
    assert_eq!(doc.body(body.id).unwrap().shape, sphere(1.0));
}

#[test]
fn history_lists_done_then_undone_steps_by_name() {
    let (mut doc, body) = with_sphere();
    doc.commit(moved(body.id, 1.0));
    doc.commit(Command::RemoveBodies(vec![body.id]));
    doc.undo();
    let history: Vec<_> = doc
        .history()
        .map(|(command, done)| (command.to_string(), done))
        .collect();
    assert_eq!(
        history,
        [
            ("Add Sphere".to_string(), true),
            ("Transform body".to_string(), true),
            ("Delete body".to_string(), false),
        ]
    );
}

#[test]
fn a_new_step_clears_redo() {
    let (mut doc, body) = with_sphere();
    doc.commit(moved(body.id, 1.0));
    doc.undo();
    doc.commit(moved(body.id, 2.0));
    assert!(!doc.can_redo());
}

#[test]
fn can_undo_and_redo_follow_the_history() {
    let mut doc = Document::empty();
    assert!(!doc.can_undo() && !doc.can_redo());
    let body = doc.new_body(sphere(1.0), Transform::IDENTITY);
    doc.commit(Command::AddBodies(vec![body]));
    assert!(doc.can_undo() && !doc.can_redo());
    doc.undo();
    assert!(!doc.can_undo() && doc.can_redo());
}

#[test]
fn bounds_hold_every_body() {
    let mut doc = Document::empty();
    assert!(doc.bounds().is_none());
    let a = doc.new_body(sphere(1.0), Transform::at(Vec3::new(-4.0, 0.0, 0.0)));
    let b = doc.new_body(sphere(2.0), Transform::at(Vec3::new(3.0, 1.0, 0.0)));
    doc.commit(Command::AddBodies(vec![a, b]));
    let (center, radius) = doc.bounds().unwrap();
    for (body, r) in [(a, 1.0), (b, 2.0)] {
        assert!((body.transform.translation - center).length() + r <= radius + 1e-12);
    }
    assert!(radius < 6.0);
}

#[test]
fn amend_changes_the_last_step_in_place() {
    let (mut doc, body) = with_sphere();
    doc.commit(moved(body.id, 1.0));
    assert!(doc.amend(moved(body.id, 5.0)));
    assert_eq!(doc.body(body.id).unwrap().transform.translation.x, 5.0);
    assert_eq!(doc.history().count(), 2);
    doc.undo();
    assert_eq!(doc.body(body.id).unwrap().transform.translation.x, 0.0);
    doc.redo();
    assert_eq!(doc.body(body.id).unwrap().transform.translation.x, 5.0);
}

#[test]
fn an_amended_add_undoes_as_a_removal() {
    let mut doc = Document::empty();
    let body = doc.new_body(sphere(1.0), Transform::IDENTITY);
    doc.commit(Command::AddBodies(vec![body]));
    let bigger = Body {
        shape: sphere(3.0),
        ..body
    };
    doc.amend(Command::AddBodies(vec![bigger]));
    assert_eq!(doc.body(body.id).unwrap().shape, sphere(3.0));
    doc.undo();
    assert!(doc.bodies().is_empty());
}

#[test]
fn a_commit_that_changes_nothing_says_so() {
    let (mut doc, body) = with_sphere();
    assert!(!doc.commit(moved(body.id, 0.0)));
    assert!(doc.commit(moved(body.id, 1.0)));
}

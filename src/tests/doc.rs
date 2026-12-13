use crate::doc::{Body, BodyId, Command, Document, Op, Recipe, Solid, Source};
use crate::kernel::Shape;
use crate::math::{Transform, Vec3};

fn sphere(radius: f64) -> Shape {
    Shape::Sphere { radius }
}

/// A document with one sphere, added as an undo step.
fn with_sphere() -> (Document, Body) {
    let mut doc = Document::empty();
    let body = doc.new_solid(sphere(1.0), Transform::IDENTITY);
    doc.commit(Command::AddBodies(vec![body.clone()]));
    (doc, body)
}

fn moved(id: BodyId, x: f64) -> Command {
    Command::SetTransforms(vec![(id, Transform::at(Vec3::new(x, 0.0, 0.0)))])
}

fn x_of(doc: &Document, id: BodyId) -> f64 {
    doc.solid(id).unwrap().transform.translation.x
}

fn solid(body: &Body) -> Solid {
    body.solid().unwrap().clone()
}

#[test]
fn default_document_has_one_box_and_no_history() {
    let doc = Document::default();
    assert_eq!(doc.bodies().len(), 1);
    assert!(matches!(solid(&doc.bodies()[0]).source, Source::Shape(Shape::Box { .. })));
    assert!(!doc.can_undo());
}

#[test]
fn add_undo_and_redo_keep_the_id() {
    let (mut doc, body) = with_sphere();
    assert_eq!(doc.bodies(), std::slice::from_ref(&body));
    assert!(doc.undo());
    assert!(doc.bodies().is_empty());
    assert!(doc.redo());
    assert_eq!(doc.bodies(), [body]);
}

#[test]
fn ids_are_never_reused() {
    let (mut doc, first) = with_sphere();
    doc.undo();
    let second = doc.new_solid(sphere(2.0), Transform::IDENTITY);
    assert_ne!(first.id, second.id);

    doc.commit(Command::AddBodies(vec![second.clone()]));
    doc.commit(Command::RemoveBodies(vec![second.id]));
    doc.undo();
    let third = doc.new_solid(sphere(3.0), Transform::IDENTITY);
    assert!(third.id > second.id);
}

#[test]
fn bodies_stay_sorted_by_id() {
    let mut doc = Document::empty();
    let bodies: Vec<_> = (0..3)
        .map(|i| doc.new_solid(sphere(1.0 + i as f64), Transform::IDENTITY))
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
    let changed = doc.solid(body.id).unwrap();
    assert_eq!(changed.source, Source::Shape(sphere(5.0)));
    assert_eq!(changed.transform.translation.x, 2.0);
    doc.undo();
    assert_eq!(doc.solid(body.id).unwrap().source, Source::Shape(sphere(1.0)));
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
    let body = doc.new_solid(sphere(1.0), Transform::IDENTITY);
    doc.commit(Command::AddBodies(vec![body.clone()]));
    assert!(doc.can_undo() && !doc.can_redo());
    doc.undo();
    assert!(!doc.can_undo() && doc.can_redo());
}

#[test]
fn bounds_hold_every_body() {
    let mut doc = Document::empty();
    assert!(doc.bounds().is_none());
    let a = doc.new_solid(sphere(1.0), Transform::at(Vec3::new(-4.0, 0.0, 0.0)));
    let b = doc.new_solid(sphere(2.0), Transform::at(Vec3::new(3.0, 1.0, 0.0)));
    doc.commit(Command::AddBodies(vec![a.clone(), b.clone()]));
    let (center, radius) = doc.bounds().unwrap();
    for (body, r) in [(a, 1.0), (b, 2.0)] {
        assert!((solid(&body).transform.translation - center).length() + r <= radius + 1e-12);
    }
    assert!(radius < 6.0);
}

#[test]
fn amend_changes_the_last_step_in_place() {
    let (mut doc, body) = with_sphere();
    doc.commit(moved(body.id, 1.0));
    assert!(doc.amend(moved(body.id, 5.0)));
    assert_eq!(x_of(&doc, body.id), 5.0);
    assert_eq!(doc.history().count(), 2);
    doc.undo();
    assert_eq!(x_of(&doc, body.id), 0.0);
    doc.redo();
    assert_eq!(x_of(&doc, body.id), 5.0);
}

#[test]
fn an_amended_add_undoes_as_a_removal() {
    let mut doc = Document::empty();
    let body = doc.new_solid(sphere(1.0), Transform::IDENTITY);
    doc.commit(Command::AddBodies(vec![body.clone()]));
    let bigger = Body {
        recipe: Recipe::Solid(Solid {
            source: Source::Shape(sphere(3.0)),
            ..solid(&body)
        }),
        ..body.clone()
    };
    doc.amend(Command::AddBodies(vec![bigger.clone()]));
    assert_eq!(doc.solid(body.id).unwrap().source, Source::Shape(sphere(3.0)));
    doc.undo();
    assert!(doc.bodies().is_empty());
}

#[test]
fn a_commit_that_changes_nothing_says_so() {
    let (mut doc, body) = with_sphere();
    assert!(!doc.commit(moved(body.id, 0.0)));
    assert!(doc.commit(moved(body.id, 1.0)));
}

/// Two spheres and their difference, the boolean added as its own step.
fn with_difference() -> (Document, [BodyId; 3]) {
    let mut doc = Document::empty();
    let a = doc.new_solid(sphere(2.0), Transform::IDENTITY);
    let b = doc.new_solid(sphere(1.0), Transform::at(Vec3::new(2.0, 0.0, 0.0)));
    doc.commit(Command::AddBodies(vec![a.clone(), b.clone()]));
    let boolean = doc.combine(Op::Difference, [a.id, b.id]).unwrap();
    doc.commit(Command::AddBodies(vec![boolean.clone()]));
    (doc, [a.id, b.id, boolean.id])
}

#[test]
fn a_boolean_hides_its_operands_until_undone() {
    let (mut doc, [a, b, boolean]) = with_difference();
    let tops = |doc: &Document| doc.tops().map(|body| body.id).collect::<Vec<_>>();
    assert_eq!(tops(&doc), [boolean]);
    assert_eq!((doc.top(a), doc.top(b)), (boolean, boolean));
    assert_eq!(doc.history().last().unwrap().0.to_string(), "Difference");
    doc.undo();
    assert_eq!(tops(&doc), [a, b]);
    doc.redo();
    assert_eq!(tops(&doc), [boolean]);
}

#[test]
fn only_two_different_top_bodies_combine() {
    let (mut doc, [a, b, boolean]) = with_difference();
    assert!(doc.combine(Op::Union, [a, b]).is_none());
    assert!(doc.combine(Op::Union, [boolean, boolean]).is_none());
    assert!(doc.combine(Op::Union, [boolean, BodyId(99)]).is_none());
    let c = doc.new_solid(sphere(1.0), Transform::IDENTITY);
    doc.commit(Command::AddBodies(vec![c.clone()]));
    let outer = doc.combine(Op::Union, [boolean, c.id]).unwrap();
    doc.commit(Command::AddBodies(vec![outer.clone()]));
    assert_eq!(doc.top(a), outer.id);
    assert_eq!(doc.solids(outer.id), [a, b, c.id]);
}

/// The second of a difference is subtracted; subtracted twice, it adds.
#[test]
fn subtracted_solids_follow_the_differences_above_them() {
    let (mut doc, [a, b, boolean]) = with_difference();
    assert!(!doc.subtracted(boolean, a));
    assert!(doc.subtracted(boolean, b));
    let block = doc.new_solid(sphere(3.0), Transform::IDENTITY);
    doc.commit(Command::AddBodies(vec![block.clone()]));
    let outer = doc.combine(Op::Difference, [block.id, boolean]).unwrap();
    doc.commit(Command::AddBodies(vec![outer.clone()]));
    assert!(!doc.subtracted(outer.id, block.id));
    assert!(doc.subtracted(outer.id, a));
    assert!(!doc.subtracted(outer.id, b));
}

#[test]
fn faces_of_a_boolean_are_its_solids_faces_in_order() {
    let (doc, [a, b, boolean]) = with_difference();
    let count = Shape::Sphere { radius: 1.0 }.element_counts()[0];
    assert_eq!(doc.face_count(boolean), 2 * count);
    assert_eq!(doc.face_source(boolean, 0), Some((a, 0)));
    assert_eq!(doc.face_source(boolean, count), Some((b, 0)));
    assert_eq!(doc.face_source(boolean, 2 * count), None);
}

#[test]
fn removing_a_part_removes_the_whole_body_as_one_step() {
    let (mut doc, [a, b, boolean]) = with_difference();
    let removal = doc.removal(&[b]);
    assert_eq!(removal, Command::RemoveBodies(vec![a, b, boolean]));
    doc.commit(removal);
    assert!(doc.bodies().is_empty());
    doc.undo();
    assert_eq!(doc.tops().map(|body| body.id).collect::<Vec<_>>(), [boolean]);
    assert_eq!(doc.top(a), boolean);
}

#[test]
fn copies_of_a_boolean_copy_its_operands() {
    let (mut doc, [a, _, boolean]) = with_difference();
    let (copies, of) = doc.copies(&[a]);
    assert_eq!(copies.len(), 3);
    let copy = of[&boolean];
    doc.commit(Command::AddBodies(copies));
    assert_eq!(doc.tops().count(), 2);
    let solids = doc.solids(copy);
    assert_eq!(solids.len(), 2);
    assert!(solids.iter().all(|&id| id > boolean && doc.top(id) == copy));
    assert_eq!(doc.solid(solids[0]), doc.solid(a));
}

#[test]
fn moving_a_solid_of_a_boolean_moves_the_boolean() {
    let (mut doc, [_, b, boolean]) = with_difference();
    let (before, _) = doc.bounding_sphere(boolean).unwrap();
    doc.commit(moved(b, 4.0));
    let (after, _) = doc.bounding_sphere(boolean).unwrap();
    assert!(after.x > before.x);
}

/// A cube of edge 2 imported from triangles, closed or with a stray
/// triangle on one of its edges, which no repair removes.
fn imported_cube(doc: &mut Document, closed: bool) -> Body {
    let mesh = Shape::Box { size: Vec3::ONE * 2.0 }.mesh(crate::kernel::DEFAULT_TOLERANCE);
    let mut points = mesh.points.clone();
    let mut triangles: Vec<[u32; 3]> = mesh.triangles.iter().map(|t| t.points).collect();
    if !closed {
        let [a, b, _] = triangles[0];
        points.push(Vec3::new(5.0, 5.0, 5.0));
        triangles.push([a, b, points.len() as u32 - 1]);
    }
    let (mesh, report) = crate::kernel::import::import(&points, &triangles, 0.5);
    doc.new_import("cube.stl".to_string(), mesh, report)
}

#[test]
fn an_import_is_a_solid_with_numbered_faces() {
    let mut doc = Document::empty();
    let body = imported_cube(&mut doc, true);
    doc.commit(Command::AddBodies(vec![body.clone()]));
    assert_eq!(doc.history().last().unwrap().0.to_string(), "Import cube.stl");
    let source = doc.solid(body.id).unwrap().source.clone();
    assert_eq!(source.element_counts(), [6, 12, 8]);
    assert_eq!(source.face_name(2).to_string(), "3");
    // A copy shares the mesh.
    let (copies, _) = doc.copies(&[body.id]);
    assert_eq!(copies[0].solid().unwrap().source, source);
    let (center, radius) = doc.bounding_sphere(body.id).unwrap();
    assert!(center.length() < 1e-12 && (radius - 3f64.sqrt()).abs() < 1e-12);
}

#[test]
fn booleans_refuse_an_open_import() {
    let mut doc = Document::empty();
    let open = imported_cube(&mut doc, false);
    let closed = imported_cube(&mut doc, true);
    let sphere = doc.new_solid(sphere(1.0), Transform::IDENTITY);
    doc.commit(Command::AddBodies(vec![open.clone(), closed.clone(), sphere.clone()]));
    assert!(doc.combine(Op::Difference, [open.id, sphere.id]).is_none());
    assert!(doc.combine(Op::Difference, [closed.id, sphere.id]).is_some());
}

#[test]
fn restore_undoes_back_to_a_mark() {
    let (mut doc, body) = with_sphere();
    let mark = doc.mark();
    doc.commit(moved(body.id, 1.0));
    doc.commit(moved(body.id, 2.0));
    doc.preview(moved(body.id, 3.0));
    assert!(doc.restore(mark));
    assert_eq!(x_of(&doc, body.id), 0.0);
    assert_eq!(doc.mark(), mark);
    assert!(doc.redo());
    assert_eq!(x_of(&doc, body.id), 1.0);
}

#[test]
fn restore_redoes_forward_to_a_mark() {
    let (mut doc, body) = with_sphere();
    doc.commit(moved(body.id, 1.0));
    let mark = doc.mark();
    doc.undo();
    doc.undo();
    assert!(doc.restore(mark));
    assert_eq!(x_of(&doc, body.id), 1.0);
}

#[test]
fn a_mark_before_the_last_step_undoes_it_amended() {
    let (mut doc, body) = with_sphere();
    doc.commit(moved(body.id, 1.0));
    doc.amend(moved(body.id, 5.0));
    assert!(doc.restore(doc.mark_before_last()));
    assert_eq!(x_of(&doc, body.id), 0.0);
}

#[test]
fn a_mark_a_new_step_replaced_is_gone() {
    let (mut doc, body) = with_sphere();
    doc.commit(moved(body.id, 1.0));
    let mark = doc.mark();
    doc.undo();
    doc.commit(moved(body.id, 2.0));
    assert!(!doc.restore(mark));
    assert_eq!(x_of(&doc, body.id), 2.0);
}

#[test]
fn imports_of_two_documents_never_share_an_id() {
    use crate::kernel::import::Report;
    let mesh = || Shape::Box { size: Vec3::ONE }.mesh(0.01);
    let ids: Vec<u64> = (0..2)
        .map(|_| {
            let mut doc = Document::empty();
            let body = doc.new_import("a.stl".into(), mesh(), Report::default());
            match &solid(&body).source {
                Source::Import(import) => import.id(),
                Source::Shape(_) => unreachable!(),
            }
        })
        .collect();
    assert_ne!(ids[0], ids[1]);
}

#[test]
fn modified_follows_the_history_from_the_save() {
    let (mut doc, body) = with_sphere();
    doc.saved_at(doc.mark());
    assert!(!doc.modified());
    doc.commit(moved(body.id, 1.0));
    assert!(doc.modified());
    doc.undo();
    assert!(!doc.modified());
    doc.redo();
    doc.saved_at(doc.mark());
    // An amend changes the saved step, so it is a change.
    doc.amend(moved(body.id, 2.0));
    assert!(doc.modified());
}

#[test]
fn a_new_document_is_not_modified() {
    assert!(!Document::default().modified());
    assert!(!Document::empty().modified());
}

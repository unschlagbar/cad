use crate::doc::{
    BodyId, Combine, Command, Document, Extrude, FeatureError, Feature, FeatureId, FeatureKind, Hole, Op, OriginPlane,
    Recipe, Revolve, Selected, SketchFeature, SketchPlane, Solid, Source,
};
use crate::kernel::Shape;
use crate::kernel::region::RegionName;
use crate::kernel::sweep::Origin;
use crate::math::{Transform, Vec3};
use crate::sketch::{Anchor, EntityId, Sketch};

fn sphere(radius: f64) -> Shape {
    Shape::Sphere { radius }
}

/// Commits `features` as one step and returns their bodies' ids.
fn add(doc: &mut Document, features: Vec<Feature>) -> Vec<BodyId> {
    let ids = features.iter().map(|f| f.id.body()).collect();
    doc.commit(doc.adding(features));
    ids
}

/// A document with one sphere, added as an undo step.
fn with_sphere() -> (Document, Feature) {
    let mut doc = Document::default();
    let feature = doc.new_solid(sphere(1.0), Transform::IDENTITY);
    add(&mut doc, vec![feature.clone()]);
    (doc, feature)
}

fn moved(id: FeatureId, x: f64) -> Command {
    Command::SetTransforms(vec![(id, Transform::at(Vec3::new(x, 0.0, 0.0)))])
}

fn x_of(doc: &Document, id: FeatureId) -> f64 {
    doc.solid(id.body()).unwrap().transform.translation.x
}

fn solid_of(feature: &Feature) -> Solid {
    match &feature.kind {
        FeatureKind::Solid(solid) => solid.clone(),
        _ => panic!("not a solid"),
    }
}

fn tops(doc: &Document) -> Vec<BodyId> {
    doc.tops().map(|body| body.id).collect()
}

#[test]
fn a_new_document_is_empty_and_has_no_history() {
    let doc = Document::default();
    assert!(doc.features().is_empty());
    assert!(doc.bodies().is_empty());
    assert!(!doc.can_undo());
}

#[test]
fn add_undo_and_redo_keep_the_id() {
    let (mut doc, feature) = with_sphere();
    assert_eq!(doc.features(), std::slice::from_ref(&feature));
    assert_eq!(tops(&doc), [feature.id.body()]);
    assert!(doc.undo());
    assert!(doc.features().is_empty() && doc.bodies().is_empty());
    assert!(doc.redo());
    assert_eq!(doc.features(), [feature]);
}

#[test]
fn ids_are_never_reused() {
    let (mut doc, first) = with_sphere();
    doc.undo();
    let second = doc.new_solid(sphere(2.0), Transform::IDENTITY);
    assert_ne!(first.id, second.id);

    add(&mut doc, vec![second.clone()]);
    doc.commit(Command::RemoveFeatures(vec![second.id]));
    doc.undo();
    let third = doc.new_solid(sphere(3.0), Transform::IDENTITY);
    assert!(third.id > second.id);
}

#[test]
fn features_keep_their_order_through_a_removal_undone() {
    let mut doc = Document::default();
    let features: Vec<_> = (0..3).map(|i| doc.new_solid(sphere(1.0 + i as f64), Transform::IDENTITY)).collect();
    add(&mut doc, features.clone());
    doc.commit(Command::RemoveFeatures(vec![features[2].id, features[0].id]));
    assert_eq!(doc.features(), &features[1..2]);
    doc.undo();
    assert_eq!(doc.features(), features);
}

#[test]
fn previews_and_commit_are_one_undo_step() {
    let (mut doc, feature) = with_sphere();
    for x in [1.0, 2.0, 3.0] {
        doc.preview(moved(feature.id, x));
    }
    doc.commit(moved(feature.id, 4.0));
    assert_eq!(x_of(&doc, feature.id), 4.0);

    assert!(doc.undo());
    assert_eq!(x_of(&doc, feature.id), 0.0);
    assert!(doc.redo());
    assert_eq!(x_of(&doc, feature.id), 4.0);
}

#[test]
fn cancel_restores_the_state_before_the_preview() {
    let (mut doc, feature) = with_sphere();
    doc.preview(moved(feature.id, 7.0));
    doc.preview(moved(feature.id, 8.0));
    assert!(doc.cancel());
    assert_eq!(x_of(&doc, feature.id), 0.0);
    doc.undo();
    assert!(!doc.can_undo());
}

#[test]
fn unchanged_commit_records_nothing() {
    let (mut doc, feature) = with_sphere();
    doc.preview(moved(feature.id, 5.0));
    doc.commit(moved(feature.id, 0.0));
    doc.commit(Command::SetFeatures(vec![feature.clone()]));
    doc.commit(Command::RemoveFeatures(vec![FeatureId(99)]));
    doc.commit(moved(FeatureId(99), 1.0));
    assert_eq!(doc.history().count(), 1);
}

#[test]
fn a_changed_shape_keeps_id_and_transform() {
    let (mut doc, feature) = with_sphere();
    doc.commit(moved(feature.id, 2.0));
    let solid = doc.solid(feature.id.body()).unwrap().clone();
    let bigger = Solid { source: Source::Shape(sphere(5.0)), ..solid };
    doc.commit(Command::SetFeatures(vec![Feature { id: feature.id, kind: FeatureKind::Solid(bigger) }]));
    let changed = doc.solid(feature.id.body()).unwrap();
    assert_eq!(changed.source, Source::Shape(sphere(5.0)));
    assert_eq!(changed.transform.translation.x, 2.0);
    assert_eq!(doc.history().last().unwrap().0.to_string(), "Change Sphere");
    doc.undo();
    assert_eq!(doc.solid(feature.id.body()).unwrap().source, Source::Shape(sphere(1.0)));
}

#[test]
fn history_lists_done_then_undone_steps_by_name() {
    let (mut doc, feature) = with_sphere();
    doc.commit(moved(feature.id, 1.0));
    doc.commit(doc.removal(&[feature.id.body()]));
    doc.undo();
    let history: Vec<_> = doc.history().map(|(command, done)| (command.to_string(), done)).collect();
    assert_eq!(
        history,
        [
            ("Add Sphere".to_string(), true),
            ("Transform body".to_string(), true),
            ("Delete feature".to_string(), false),
        ]
    );
}

#[test]
fn a_new_step_clears_redo() {
    let (mut doc, feature) = with_sphere();
    doc.commit(moved(feature.id, 1.0));
    doc.undo();
    doc.commit(moved(feature.id, 2.0));
    assert!(!doc.can_redo());
}

#[test]
fn can_undo_and_redo_follow_the_history() {
    let mut doc = Document::default();
    assert!(!doc.can_undo() && !doc.can_redo());
    let feature = doc.new_solid(sphere(1.0), Transform::IDENTITY);
    add(&mut doc, vec![feature]);
    assert!(doc.can_undo() && !doc.can_redo());
    doc.undo();
    assert!(!doc.can_undo() && doc.can_redo());
}

#[test]
fn bounds_hold_every_body() {
    let mut doc = Document::default();
    assert!(doc.bounds().is_none());
    let a = doc.new_solid(sphere(1.0), Transform::at(Vec3::new(-4.0, 0.0, 0.0)));
    let b = doc.new_solid(sphere(2.0), Transform::at(Vec3::new(3.0, 1.0, 0.0)));
    add(&mut doc, vec![a.clone(), b.clone()]);
    let (center, radius) = doc.bounds().unwrap();
    for (feature, r) in [(a, 1.0), (b, 2.0)] {
        assert!((solid_of(&feature).transform.translation - center).length() + r <= radius + 1e-12);
    }
    assert!(radius < 6.0);
}

#[test]
fn amend_changes_the_last_step_in_place() {
    let (mut doc, feature) = with_sphere();
    doc.commit(moved(feature.id, 1.0));
    assert!(doc.amend(moved(feature.id, 5.0)));
    assert_eq!(x_of(&doc, feature.id), 5.0);
    assert_eq!(doc.history().count(), 2);
    doc.undo();
    assert_eq!(x_of(&doc, feature.id), 0.0);
    doc.redo();
    assert_eq!(x_of(&doc, feature.id), 5.0);
}

#[test]
fn an_amended_add_undoes_as_a_removal() {
    let mut doc = Document::default();
    let feature = doc.new_solid(sphere(1.0), Transform::IDENTITY);
    add(&mut doc, vec![feature.clone()]);
    let bigger = Solid { source: Source::Shape(sphere(3.0)), ..solid_of(&feature) };
    doc.amend(Command::AddFeatures(vec![(0, Feature { id: feature.id, kind: FeatureKind::Solid(bigger) })]));
    assert_eq!(doc.solid(feature.id.body()).unwrap().source, Source::Shape(sphere(3.0)));
    doc.undo();
    assert!(doc.bodies().is_empty());
}

#[test]
fn a_commit_that_changes_nothing_says_so() {
    let (mut doc, feature) = with_sphere();
    assert!(!doc.commit(moved(feature.id, 0.0)));
    assert!(doc.commit(moved(feature.id, 1.0)));
}

/// Two spheres and their difference, the boolean added as its own step.
fn with_difference() -> (Document, [FeatureId; 3]) {
    let mut doc = Document::default();
    let a = doc.new_solid(sphere(2.0), Transform::IDENTITY);
    let b = doc.new_solid(sphere(1.0), Transform::at(Vec3::new(2.0, 0.0, 0.0)));
    add(&mut doc, vec![a.clone(), b.clone()]);
    let boolean = doc.combine(Op::Difference, [a.id.body(), b.id.body()]).unwrap();
    add(&mut doc, vec![boolean.clone()]);
    (doc, [a.id, b.id, boolean.id])
}

#[test]
fn a_boolean_keeps_its_target_and_hides_its_tool_until_undone() {
    let (mut doc, [a, b, _]) = with_difference();
    let (a, b) = (a.body(), b.body());
    assert_eq!(tops(&doc), [a]);
    assert!(matches!(doc.body(a).unwrap().recipe, Recipe::Boolean { op: Op::Difference, .. }));
    assert_eq!(doc.top(b), a);
    assert_eq!(doc.history().last().unwrap().0.to_string(), "Difference");
    doc.undo();
    assert_eq!(tops(&doc), [a, b]);
    doc.redo();
    assert_eq!(tops(&doc), [a]);
}

#[test]
fn only_two_different_top_bodies_combine() {
    let (mut doc, [a, b, _]) = with_difference();
    let (a, b) = (a.body(), b.body());
    assert!(doc.combine(Op::Union, [a, b]).is_none());
    assert!(doc.combine(Op::Union, [a, a]).is_none());
    assert!(doc.combine(Op::Union, [a, BodyId(99)]).is_none());
    let c = doc.new_solid(sphere(1.0), Transform::IDENTITY);
    let c = add(&mut doc, vec![c])[0];
    let outer = doc.combine(Op::Union, [a, c]).unwrap();
    add(&mut doc, vec![outer]);
    assert_eq!(tops(&doc), [a]);
    assert_eq!(doc.solids(a).len(), 3);
    assert_eq!(doc.solids(a)[1], b);
    assert_eq!(doc.solids(a)[2], c);
}

/// The second of a difference is subtracted; subtracted twice, it adds.
#[test]
fn subtracted_solids_follow_the_differences_above_them() {
    let (mut doc, [a, b, _]) = with_difference();
    let (a, b) = (a.body(), b.body());
    let solid_a = doc.solids(a)[0];
    assert!(!doc.subtracted(a, solid_a));
    assert!(doc.subtracted(a, b));
    let block = doc.new_solid(sphere(3.0), Transform::IDENTITY);
    let block = add(&mut doc, vec![block])[0];
    let outer = doc.combine(Op::Difference, [block, a]).unwrap();
    add(&mut doc, vec![outer]);
    let solid_block = doc.solids(block)[0];
    assert!(!doc.subtracted(block, solid_block));
    assert!(doc.subtracted(block, solid_a));
    assert!(!doc.subtracted(block, b));
}

#[test]
fn faces_of_a_boolean_are_its_solids_faces_in_order() {
    let (doc, [a, b, _]) = with_difference();
    let (a, b) = (a.body(), b.body());
    let count = Shape::Sphere { radius: 1.0 }.element_counts()[0];
    assert_eq!(doc.face_count(a), 2 * count);
    assert_eq!(doc.face_source(a, 0), Some((doc.solids(a)[0], 0)));
    assert_eq!(doc.face_source(a, count), Some((b, 0)));
    assert_eq!(doc.face_source(a, 2 * count), None);
}

#[test]
fn removing_a_part_removes_the_features_of_its_body_as_one_step() {
    let (mut doc, [a, b, boolean]) = with_difference();
    let removal = doc.removal(&[b.body()]);
    assert_eq!(removal, Command::RemoveFeatures(vec![a, b, boolean]));
    doc.commit(removal);
    assert!(doc.bodies().is_empty());
    doc.undo();
    assert_eq!(tops(&doc), [a.body()]);
    assert_eq!(doc.top(b.body()), a.body());
}

#[test]
fn copies_of_a_boolean_copy_its_features() {
    let (mut doc, [a, _, _]) = with_difference();
    let (copies, of) = doc.copies(&[a.body()]);
    assert_eq!(copies.len(), 3);
    let copy = of[&a.body()];
    add(&mut doc, copies);
    assert_eq!(tops(&doc), [a.body(), copy]);
    let solids = doc.solids(copy);
    assert_eq!(solids.len(), 2);
    assert_eq!(doc.solid(solids[0]), doc.solid(doc.solids(a.body())[0]));
}

#[test]
fn moving_a_solid_of_a_boolean_moves_the_boolean() {
    let (mut doc, [a, b, _]) = with_difference();
    let before = doc.bounding_sphere(a.body()).unwrap();
    // What it subtracts never reaches past its target.
    let (placer, _) = doc.placement(b.body()).unwrap();
    assert_eq!(placer, b);
    doc.commit(moved(placer, 4.0));
    assert_eq!(doc.bounding_sphere(a.body()), Some(before));
    let (placer, _) = doc.placement(doc.solids(a.body())[0]).unwrap();
    assert_eq!(placer, a);
    doc.commit(moved(placer, 4.0));
    let (after, _) = doc.bounding_sphere(a.body()).unwrap();
    assert!(after.x > before.0.x);
}

/// A cube of edge 2 imported from triangles, closed or with a stray
/// triangle on one of its edges, which no repair removes.
fn imported_cube(doc: &mut Document, closed: bool) -> Feature {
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
    let mut doc = Document::default();
    let feature = imported_cube(&mut doc, true);
    let body = add(&mut doc, vec![feature])[0];
    assert_eq!(doc.history().last().unwrap().0.to_string(), "Import cube.stl");
    let source = doc.solid(body).unwrap().source.clone();
    assert_eq!(source.element_counts(), [6, 12, 8]);
    assert_eq!(source.face_name(2).to_string(), "3");
    // A copy shares the mesh.
    let (copies, _) = doc.copies(&[body]);
    assert_eq!(solid_of(&copies[0]).source, source);
    let (center, radius) = doc.bounding_sphere(body).unwrap();
    assert!(center.length() < 1e-12 && (radius - 3f64.sqrt()).abs() < 1e-12);
}

#[test]
fn booleans_refuse_an_open_import() {
    let mut doc = Document::default();
    let open = imported_cube(&mut doc, false);
    let closed = imported_cube(&mut doc, true);
    let sphere = doc.new_solid(sphere(1.0), Transform::IDENTITY);
    let [open, closed, sphere] = add(&mut doc, vec![open, closed, sphere])[..] else { unreachable!() };
    assert!(doc.combine(Op::Difference, [open, sphere]).is_none());
    assert!(doc.combine(Op::Difference, [closed, sphere]).is_some());
}

#[test]
fn restore_undoes_back_to_a_mark() {
    let (mut doc, feature) = with_sphere();
    let mark = doc.mark();
    doc.commit(moved(feature.id, 1.0));
    doc.commit(moved(feature.id, 2.0));
    doc.preview(moved(feature.id, 3.0));
    assert!(doc.restore(mark));
    assert_eq!(x_of(&doc, feature.id), 0.0);
    assert_eq!(doc.mark(), mark);
    assert!(doc.redo());
    assert_eq!(x_of(&doc, feature.id), 1.0);
}

#[test]
fn restore_redoes_forward_to_a_mark() {
    let (mut doc, feature) = with_sphere();
    doc.commit(moved(feature.id, 1.0));
    let mark = doc.mark();
    doc.undo();
    doc.undo();
    assert!(doc.restore(mark));
    assert_eq!(x_of(&doc, feature.id), 1.0);
}

#[test]
fn a_mark_before_the_last_step_undoes_it_amended() {
    let (mut doc, feature) = with_sphere();
    doc.commit(moved(feature.id, 1.0));
    doc.amend(moved(feature.id, 5.0));
    assert!(doc.restore(doc.mark_before_last()));
    assert_eq!(x_of(&doc, feature.id), 0.0);
}

#[test]
fn a_mark_a_new_step_replaced_is_gone() {
    let (mut doc, feature) = with_sphere();
    doc.commit(moved(feature.id, 1.0));
    let mark = doc.mark();
    doc.undo();
    doc.commit(moved(feature.id, 2.0));
    assert!(!doc.restore(mark));
    assert_eq!(x_of(&doc, feature.id), 2.0);
}

#[test]
fn imports_of_two_documents_never_share_an_id() {
    use crate::kernel::import::Report;
    let mesh = || Shape::Box { size: Vec3::ONE }.mesh(0.01);
    let ids: Vec<u64> = (0..2)
        .map(|_| {
            let mut doc = Document::default();
            solid_of(&doc.new_import("a.stl".into(), mesh(), Report::default())).source.mesh_id().unwrap()
        })
        .collect();
    assert_ne!(ids[0], ids[1]);
}

#[test]
fn modified_follows_the_history_from_the_save() {
    let (mut doc, feature) = with_sphere();
    doc.saved_at(doc.mark());
    assert!(!doc.modified());
    doc.commit(moved(feature.id, 1.0));
    assert!(doc.modified());
    doc.undo();
    assert!(!doc.modified());
    doc.redo();
    doc.saved_at(doc.mark());
    // An amend changes the saved step, so it is a change.
    doc.amend(moved(feature.id, 2.0));
    assert!(doc.modified());
}

#[test]
fn a_new_document_is_not_modified() {
    assert!(!Document::default().modified());
    assert!(!Document::default().modified());
}

/// A box of edge 10 on the origin and a hole down through its top.
fn box_with_hole() -> (Document, Feature, Feature) {
    let mut doc = Document::default();
    let block = doc.new_solid(Shape::Box { size: Vec3::ONE * 10.0 }, Transform::IDENTITY);
    add(&mut doc, vec![block.clone()]);
    let hole = Hole { at: Vec3::new(0.0, 0.0, 5.0), normal: Vec3::Z, diameter: 2.0, depth: 20.0 };
    let hole = doc.new_hole(block.id.body(), hole).unwrap();
    add(&mut doc, vec![hole.clone()]);
    (doc, block, hole)
}

#[test]
fn an_early_edit_rebuilds_the_features_after_it() {
    let (mut doc, block, _) = box_with_hole();
    let body = block.id.body();
    assert_eq!(doc.history().last().unwrap().0.to_string(), "Hole");
    assert_eq!(doc.solids(body).len(), 2);
    let wider = Solid { source: Source::Shape(Shape::Box { size: Vec3::new(30.0, 10.0, 10.0) }), ..solid_of(&block) };
    doc.commit(Command::SetFeatures(vec![Feature { id: block.id, kind: FeatureKind::Solid(wider.clone()) }]));
    // The hole still cuts the box, which keeps its id.
    assert_eq!(tops(&doc), [body]);
    assert!(matches!(doc.body(body).unwrap().recipe, Recipe::Boolean { op: Op::Difference, .. }));
    assert_eq!(doc.solid(doc.solids(body)[0]), Some(&wider));
    assert!(doc.errors().is_empty());
    doc.undo();
    assert_eq!(doc.solid(doc.solids(body)[0]), Some(&solid_of(&block)));
}

#[test]
fn a_feature_whose_body_is_gone_reports_it_and_the_rest_go_on() {
    let (mut doc, block, hole) = box_with_hole();
    let other = doc.new_solid(sphere(1.0), Transform::at(Vec3::new(20.0, 0.0, 0.0)));
    add(&mut doc, vec![other.clone()]);
    doc.commit(Command::RemoveFeatures(vec![block.id]));
    assert_eq!(doc.errors(), [(hole.id, FeatureError::MissingBody(block.id.body()))]);
    assert_eq!(tops(&doc), [other.id.body()]);
    doc.undo();
    assert!(doc.errors().is_empty());
    assert_eq!(tops(&doc), [block.id.body(), other.id.body()]);
}

#[test]
fn the_rollback_marker_leaves_later_features_out() {
    let (mut doc, block, _) = box_with_hole();
    doc.commit(Command::SetRollback(1));
    assert_eq!(doc.rollback(), 1);
    assert!(matches!(doc.body(block.id.body()).unwrap().recipe, Recipe::Solid(_)));
    // A feature added now goes in at the marker.
    let added = doc.new_solid(sphere(1.0), Transform::IDENTITY);
    add(&mut doc, vec![added.clone()]);
    assert_eq!(doc.features()[1], added);
    assert_eq!(doc.rollback(), 2);
    doc.undo();
    doc.undo();
    assert_eq!(doc.rollback(), 2);
    assert_eq!(doc.solids(block.id.body()).len(), 2);
}

/// A sketch on the top face of the box with a circle of radius 1 around
/// the face's centre, and the circle's region.
fn sketch_on_top(doc: &mut Document, block: BodyId) -> (Feature, RegionName) {
    let face = (0..doc.face_count(block)).find(|&f| doc.face_ref(block, f).is_some_and(|r| {
        let solid = doc.solid(doc.solids(block)[0]).unwrap();
        solid.source.face_name(f).to_string() == "box +Z" && r.feature == FeatureId(block.0)
    }));
    let face = doc.face_ref(block, face.unwrap()).unwrap();
    let mut sketch = Sketch::new();
    sketch.add_circle(Sketch::ORIGIN, 1.0).unwrap();
    let region = sketch.profiles()[0].name();
    let plane = SketchPlane::OnFace { face, fallback: Transform::IDENTITY };
    let feature = doc.new_feature(FeatureKind::Sketch(SketchFeature { plane, sketch, references: Default::default() }));
    (feature, region)
}

#[test]
fn a_sketch_on_a_face_follows_it_and_keeps_its_plane_when_it_is_gone() {
    let mut doc = Document::default();
    let block = doc.new_solid(Shape::Box { size: Vec3::ONE * 10.0 }, Transform::IDENTITY);
    add(&mut doc, vec![block.clone()]);
    let (sketch, region) = sketch_on_top(&mut doc, block.id.body());
    let boss = Extrude { sketch: sketch.id, regions: vec![region], from: 0.0, to: 3.0, op: Combine::With(Op::Union, block.id.body()), through: false };
    let boss = doc.new_feature(FeatureKind::Extrude(boss));
    add(&mut doc, vec![sketch.clone(), boss]);
    assert!(doc.errors().is_empty());
    let frame = doc.frame(sketch.id).unwrap();
    assert!((frame.translation.z - 5.0).abs() < 1e-12);
    // The boss is a swept solid on the sketch's frame, united with the box.
    let solids = doc.solids(block.id.body());
    assert_eq!(solids.len(), 2);
    let swept = doc.solid(solids[1]).unwrap();
    assert!(matches!(swept.source, Source::Swept(_)) && swept.transform == frame);
    assert_eq!(doc.solid(solids[1]).unwrap().source.face_name(1).to_string(), "end cap");

    // A taller box moves the sketch up with its face.
    let taller = Solid { source: Source::Shape(Shape::Box { size: Vec3::new(10.0, 10.0, 20.0) }), ..solid_of(&block) };
    doc.commit(Command::SetFeatures(vec![Feature { id: block.id, kind: FeatureKind::Solid(taller) }]));
    assert!((doc.frame(sketch.id).unwrap().translation.z - 10.0).abs() < 1e-12);

    // A sphere has no such face: the sketch stays where it was, and says why.
    let round = Solid { source: Source::Shape(sphere(5.0)), ..solid_of(&block) };
    doc.commit(Command::SetFeatures(vec![Feature { id: block.id, kind: FeatureKind::Solid(round) }]));
    assert_eq!(doc.errors(), [(sketch.id, crate::doc::FeatureError::MissingFace)]);
    assert!((doc.frame(sketch.id).unwrap().translation.z - 10.0).abs() < 1e-12);
    assert_eq!(doc.solids(block.id.body()).len(), 2);
}

#[test]
fn a_sweep_is_kept_while_its_inputs_stay_and_follows_a_moved_sketch() {
    let mut doc = Document::default();
    let mut sketch = Sketch::new();
    let circle = sketch.add_circle(Sketch::ORIGIN, 2.0).unwrap();
    let plane = SketchPlane::Placed(Transform::IDENTITY);
    let sketch = doc.new_feature(FeatureKind::Sketch(SketchFeature { plane, sketch, references: Default::default() }));
    let pin = Extrude { sketch: sketch.id, regions: vec![vec![(circle.0, true)]], from: 0.0, to: 5.0, op: Combine::New, through: false };
    let pin = doc.new_feature(FeatureKind::Extrude(pin));
    add(&mut doc, vec![sketch.clone(), pin.clone()]);
    let body = pin.id.body();
    assert_eq!(tops(&doc), [body]);
    let source = doc.solid(body).unwrap().source.clone();
    assert_eq!(source.face_name(0).to_string(), "start cap");
    assert_eq!(doc.solid(body).unwrap().source.swept_face(Origin::Side(circle.0)), Some(2));

    // Moving the body moves its sketch; the sweep is the same mesh.
    let (placer, _) = doc.placement(body).unwrap();
    assert_eq!(placer, sketch.id);
    doc.commit(moved(placer, 3.0));
    let moved_solid = doc.solid(body).unwrap();
    assert_eq!(moved_solid.source, source);
    assert_eq!(moved_solid.transform.translation.x, 3.0);
}

#[test]
fn a_revolve_turns_a_region_round_a_line_of_its_sketch() {
    let mut doc = Document::default();
    let mut sketch = Sketch::new();
    let center = sketch.add_point([4.0, 0.0]);
    let circle = sketch.add_circle(center, 1.0).unwrap();
    // An axis away from the circle, and one whose line runs through it.
    let [a, b, c, d] = [[0.0, 0.0], [0.0, 1.0], [4.0, 3.0], [4.0, 5.0]].map(|p| sketch.add_point(p));
    let (beside, through) = (sketch.add_line(a, b).unwrap(), sketch.add_line(c, d).unwrap());
    let region = vec![(circle.0, true)];
    let plane = SketchPlane::Placed(Transform::IDENTITY);
    let sketch = doc.new_feature(FeatureKind::Sketch(SketchFeature { plane, sketch, references: Default::default() }));
    let revolve = |axis: EntityId| Revolve { sketch: sketch.id, regions: vec![region.clone()], axis, angle: std::f64::consts::PI, op: Combine::New };
    let ring = doc.new_feature(FeatureKind::Revolve(revolve(beside)));
    let across = doc.new_feature(FeatureKind::Revolve(revolve(through)));
    let not_a_line = doc.new_feature(FeatureKind::Revolve(revolve(circle)));
    add(&mut doc, vec![sketch, ring.clone(), across.clone(), not_a_line.clone()]);
    assert_eq!(doc.errors(), [(across.id, FeatureError::CrossesAxis), (not_a_line.id, FeatureError::MissingAxis)]);
    assert_eq!(tops(&doc), [ring.id.body()]);
    assert_eq!(doc.solid(ring.id.body()).unwrap().source.name(), "Revolve");
}

/// The face of box `block` named `name`.
fn box_face(doc: &Document, block: BodyId, name: &str) -> (u32, crate::doc::FaceRef) {
    let solid = doc.solid(doc.solids(block)[0]).unwrap();
    let face = (0..doc.face_count(block)).find(|&f| solid.source.face_name(f).to_string() == name).unwrap();
    (face, doc.face_ref(block, face).unwrap())
}

#[test]
fn a_sketch_on_the_model_follows_its_edges_and_corners() {
    use crate::doc::ModelRef;
    use crate::sketch::{Constraint, Reference};

    let mut doc = Document::default();
    let block = doc.new_solid(Shape::Box { size: Vec3::ONE * 10.0 }, Transform::IDENTITY);
    add(&mut doc, vec![block.clone()]);
    let body = block.id.body();
    let ((top_index, top), (_, side), (_, front)) = (box_face(&doc, body, "box +Z"), box_face(&doc, body, "box +X"), box_face(&doc, body, "box +Y"));
    let frame = doc.face_frame(body, top_index).unwrap();
    // The +X edge of the top, and its corner with the +Y edge, in the sketch's axes.
    let edge = doc.place_reference(&ModelRef::Section(side), frame, Reference::Line([0.0, 0.0], [0.0, 1.0])).unwrap();
    let corner = doc.place_reference(&ModelRef::Corner(side, front), frame, Reference::Point([0.0, 0.0])).unwrap();
    let Reference::Line(a, b) = edge else { panic!("{edge:?}") };
    assert!((a[0] - 5.0).abs() < 1e-12 && (b[0] - 5.0).abs() < 1e-12, "{edge:?}");
    assert_eq!(corner, Reference::Point([5.0, 5.0]));

    let mut sketch = Sketch::new();
    let (edge, corner) = (sketch.add_reference(edge), sketch.add_reference(corner));
    let on = sketch.add_point([1.0, 2.0]);
    sketch.constrain(Constraint::PointOnLine(on, edge)).unwrap();
    let end = sketch.add_point([-1.0, -1.0]);
    let line = sketch.add_line(corner, end).unwrap();
    let close = |a: Option<[f64; 2]>, b: [f64; 2]| a.is_some_and(|a| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-9);
    assert!(close(sketch.point(on), [5.0, 2.0]), "{:?}", sketch.point(on));
    assert!(sketch.profiles().is_empty(), "references bound no region");
    let references = [(edge, ModelRef::Section(side)), (corner, ModelRef::Corner(side, front))].into();
    let plane = SketchPlane::OnFace { face: top, fallback: frame };
    let feature = doc.new_feature(FeatureKind::Sketch(SketchFeature { plane, sketch, references }));
    add(&mut doc, vec![feature.clone()]);
    assert!(doc.errors().is_empty(), "{:?}", doc.errors());

    // A wider box: the point stays on the edge and the line on the corner.
    let wider = Solid { source: Source::Shape(Shape::Box { size: Vec3::new(20.0, 10.0, 10.0) }), ..solid_of(&block) };
    doc.commit(Command::SetFeatures(vec![Feature { id: block.id, kind: FeatureKind::Solid(wider) }]));
    assert!(doc.errors().is_empty(), "{:?}", doc.errors());
    let evaluated = doc.sketch(feature.id).unwrap();
    let at = evaluated.point(on).unwrap();
    assert!((at[0] - 10.0).abs() < 1e-9 && (at[1] - 2.0).abs() < 1e-9, "{at:?}");
    assert_eq!(evaluated.reference(corner), Some(Reference::Point([10.0, 5.0])));
    assert_eq!(evaluated.entity(line), Some(&crate::sketch::Entity::Line { start: corner, end }));
    assert_eq!(evaluated.point(end), Some([-1.0, -1.0]), "what is free does not move");

    // An undo puts it back.
    doc.undo();
    assert!(close(doc.sketch(feature.id).unwrap().point(on), [5.0, 2.0]));
}

#[test]
fn a_sketch_that_cannot_follow_the_model_keeps_its_points_and_shows_what_breaks() {
    use crate::doc::ModelRef;
    use crate::sketch::{Constraint, Reference};

    let mut doc = Document::default();
    let block = doc.new_solid(Shape::Box { size: Vec3::ONE * 10.0 }, Transform::IDENTITY);
    add(&mut doc, vec![block.clone()]);
    let body = block.id.body();
    let ((top_index, top), (_, side)) = (box_face(&doc, body, "box +Z"), box_face(&doc, body, "box +X"));
    let frame = doc.face_frame(body, top_index).unwrap();
    let edge = doc.place_reference(&ModelRef::Section(side), frame, Reference::Line([0.0, 0.0], [0.0, 1.0])).unwrap();
    let mut sketch = Sketch::new();
    let edge = sketch.add_reference(edge);
    let p = sketch.add_point([5.0, 1.0]);
    sketch.constrain(Constraint::PointOnLine(p, edge)).unwrap();
    let reach = sketch.constrain(Constraint::Distance { a: Sketch::ORIGIN, b: p, value: 6.0 }).unwrap();
    let before = sketch.point(p).unwrap();
    let references = [(edge, ModelRef::Section(side))].into();
    let plane = SketchPlane::OnFace { face: top, fallback: frame };
    let feature = doc.new_feature(FeatureKind::Sketch(SketchFeature { plane, sketch, references }));
    add(&mut doc, vec![feature.clone()]);
    assert!(doc.errors().is_empty());

    // The edge moves out of the point's reach.
    let wider = Solid { source: Source::Shape(Shape::Box { size: Vec3::new(20.0, 10.0, 10.0) }), ..solid_of(&block) };
    doc.commit(Command::SetFeatures(vec![Feature { id: block.id, kind: FeatureKind::Solid(wider) }]));
    assert_eq!(doc.errors(), [(feature.id, FeatureError::Unsolved)]);
    let evaluated = doc.sketch(feature.id).unwrap();
    assert_eq!(evaluated.point(p), Some(before), "the point stays");
    let Some(Reference::Line(a, _)) = evaluated.reference(edge) else { panic!() };
    assert!((a[0] - 10.0).abs() < 1e-9, "the edge is where the model is: {a:?}");
    // Either the point leaves the edge or it leaves the distance: both say so.
    let broken = evaluated.unsatisfied();
    assert!(!broken.is_empty() && broken.iter().all(|&c| c == reach || matches!(evaluated.constraint(c), Some(Constraint::PointOnLine(..)))), "{broken:?}");
}

#[test]
fn the_origin_planes_face_up_front_and_right_with_their_y_up() {
    let [top, front, right] = crate::doc::OriginPlane::ALL.map(crate::doc::OriginPlane::frame);
    let axes = |frame: Transform| [Vec3::X, Vec3::Y, Vec3::Z].map(|v| frame.rotation.rotate(v));
    let close = |a: Vec3, b: Vec3| (a - b).length() < 1e-12;
    let [x, y, z] = axes(top);
    assert!(close(x, Vec3::X) && close(y, Vec3::Y) && close(z, Vec3::Z));
    let [x, y, z] = axes(front);
    assert!(close(x, Vec3::X) && close(y, Vec3::Z) && close(z, -Vec3::Y), "{x:?} {y:?} {z:?}");
    let [x, y, z] = axes(right);
    assert!(close(x, Vec3::Y) && close(y, Vec3::Z) && close(z, Vec3::X), "{x:?} {y:?} {z:?}");
}

#[test]
fn a_sketchs_regions_are_found_along_a_ray() {
    let mut doc = Document::default();
    let mut sketch = Sketch::new();
    sketch.draw_rectangle(Anchor::Free([0.0, 0.0]), Anchor::Free([4.0, 2.0])).unwrap();
    let plane = SketchPlane::Placed(Transform::at(Vec3::new(0.0, 0.0, 5.0)));
    let feature = doc.new_feature(FeatureKind::Sketch(SketchFeature { plane, sketch, references: Default::default() }));
    let id = feature.id;
    add(&mut doc, vec![feature]);
    assert_eq!(doc.regions(id).len(), 1);
    let down = Vec3::new(0.0, 0.0, -2.0);
    let (distance, hit) = doc.sheet_at(Vec3::new(1.0, 1.0, 9.0), down, None, |_| false).unwrap();
    assert!((distance - 2.0).abs() < 1e-12, "in lengths of the ray's direction");
    assert_eq!(hit, Selected::Region(id, doc.regions(id)[0].name.clone()));
    let beside = doc.sheet_at(Vec3::new(5.0, 1.0, 9.0), down, None, |_| false);
    assert_eq!(beside, Some((4.5, Selected::Plane(OriginPlane::Top))), "beside it, the floor");
    assert!(doc.sheet_at(Vec3::new(1.0, 1.0, 9.0), -down, None, |_| false).is_none(), "behind the ray");
}

#[test]
fn origin_planes_are_found_along_a_ray_within_their_squares() {
    let mut doc = Document::default();
    let half = doc.origin_plane_half();
    let front = doc.sheet_at(Vec3::new(10.0, -80.0, 20.0), Vec3::Y, None, |_| false);
    assert_eq!(front, Some((80.0, Selected::Plane(OriginPlane::Front))));
    let right = doc.sheet_at(Vec3::new(90.0, 20.0, 30.0), -Vec3::X, None, |_| false);
    assert_eq!(right, Some((90.0, Selected::Plane(OriginPlane::Right))));
    let past = Vec3::new(half + 1.0, 0.0, 9.0);
    assert!(doc.sheet_at(past, Vec3::new(0.0, 0.0, -1.0), None, |_| false).is_none(), "past the square's side");
    // A body reaching farther grows them.
    let shape = Shape::Box { size: Vec3::new(10.0, 10.0, 10.0) };
    let feature = doc.new_solid(shape, Transform::at(Vec3::new(200.0, 0.0, 0.0)));
    add(&mut doc, vec![feature]);
    assert!(doc.origin_plane_half() > 200.0);
    assert!(doc.sheet_at(past, Vec3::new(0.0, 0.0, -1.0), None, |_| false).is_some());
}

#[test]
fn a_region_wins_over_the_origin_plane_it_lies_on() {
    let mut doc = Document::default();
    let mut sketch = Sketch::new();
    sketch.draw_rectangle(Anchor::Free([0.0, 0.0]), Anchor::Free([4.0, 2.0])).unwrap();
    let plane = SketchPlane::Placed(OriginPlane::Top.frame());
    let feature = doc.new_feature(FeatureKind::Sketch(SketchFeature { plane, sketch, references: Default::default() }));
    let id = feature.id;
    add(&mut doc, vec![feature]);
    let (_, hit) = doc.sheet_at(Vec3::new(1.0, 1.0, 9.0), Vec3::new(0.0, 0.0, -1.0), None, |_| true).unwrap();
    assert_eq!(hit, Selected::Region(id, doc.regions(id)[0].name.clone()));
}

fn ray_hit(distance: f64, point: Vec3) -> crate::doc::RayHit {
    crate::doc::RayHit { distance, point, precision: 1e-6 }
}

#[test]
fn a_region_on_the_face_hit_is_in_front_of_it_however_far_the_hit_seems() {
    let mut doc = Document::default();
    let mut sketch = Sketch::new();
    sketch.draw_rectangle(Anchor::Free([0.0, 0.0]), Anchor::Free([4.0, 2.0])).unwrap();
    let plane = SketchPlane::Placed(Transform::at(Vec3::new(0.0, 0.0, 5.0)));
    let feature = doc.new_feature(FeatureKind::Sketch(SketchFeature { plane, sketch, references: Default::default() }));
    let id = feature.id;
    add(&mut doc, vec![feature]);
    let (origin, down) = (Vec3::new(1.0, 1.0, 9.0), Vec3::new(0.0, 0.0, -1.0));
    // The pick's point lies on the face, half a pixel beside the ray, so its
    // distance along the ray is off by the face's slope.
    let on_face = doc.sheet_at(origin, down, Some(ray_hit(3.5, Vec3::new(1.2, 1.0, 5.0))), |_| false);
    assert_eq!(on_face, Some((4.0, Selected::Region(id, doc.regions(id)[0].name.clone()))));
    let above = doc.sheet_at(origin, down, Some(ray_hit(3.5, Vec3::new(1.0, 1.0, 5.5))), |_| false);
    assert!(above.is_none(), "a face above the region hides it");
}

#[test]
fn an_origin_plane_in_front_of_something_counts_only_near_its_outline() {
    let mut doc = Document::default();
    let mut sketch = Sketch::new();
    sketch.draw_rectangle(Anchor::Free([0.0, 0.0]), Anchor::Free([4.0, 2.0])).unwrap();
    let plane = SketchPlane::Placed(Transform::at(Vec3::new(0.0, 0.0, -5.0)));
    let feature = doc.new_feature(FeatureKind::Sketch(SketchFeature { plane, sketch, references: Default::default() }));
    let id = feature.id;
    add(&mut doc, vec![feature]);
    let (origin, down) = (Vec3::new(1.0, 1.0, 9.0), Vec3::new(0.0, 0.0, -1.0));
    let region = Selected::Region(id, doc.regions(id)[0].name.clone());
    let (_, inside) = doc.sheet_at(origin, down, None, |_| false).unwrap();
    assert_eq!(inside, region, "the floor in front of the region does not hide it");
    let (_, rim) = doc.sheet_at(origin, down, None, |_| true).unwrap();
    assert_eq!(rim, Selected::Plane(OriginPlane::Top), "near its outline the floor wins");
    let before_body = doc.sheet_at(Vec3::new(-20.0, 9.0, 9.0), down, Some(ray_hit(12.0, Vec3::new(-20.0, 9.0, -3.0))), |_| false);
    assert!(before_body.is_none(), "nor does it hide a body");
    let (_, alone) = doc.sheet_at(Vec3::new(-20.0, 9.0, 9.0), down, None, |_| false).unwrap();
    assert_eq!(alone, Selected::Plane(OriginPlane::Top), "with nothing behind, anywhere inside");
    let hit = doc.origin_planes_at(Vec3::new(-20.0, 9.0, 9.0), down);
    let half = doc.origin_plane_half();
    assert!(hit.iter().any(|h| h.plane == OriginPlane::Top && h.outline == [Vec3::new(-half, 9.0, 0.0), Vec3::new(-20.0, half, 0.0)]));
}

#[test]
fn what_a_boolean_takes_away_does_not_widen_the_bounds_or_the_origin_planes() {
    let mut doc = Document::default();
    let block = doc.new_solid(Shape::Box { size: Vec3::ONE * 80.0 }, Transform::IDENTITY);
    let long = Shape::Cylinder { radius: 5.0, height: 400.0 };
    let tool = doc.new_solid(long, Transform::IDENTITY);
    let other = doc.new_solid(long, Transform::IDENTITY);
    let (block_id, tool_id, other_id) = (block.id.body(), tool.id.body(), other.id.body());
    assert!(doc.commit(doc.adding(vec![block])));
    let (half, framed) = (doc.origin_plane_half(), doc.framed());
    assert!(doc.commit(doc.adding(vec![tool, other])));
    let cut = doc.combine(Op::Difference, [block_id, tool_id]).unwrap();
    assert!(doc.commit(doc.adding(vec![cut])));
    let common = doc.combine(Op::Intersection, [other_id, block_id]).unwrap();
    assert!(doc.commit(doc.adding(vec![common])));
    assert_eq!(doc.tops().count(), 1);
    assert_eq!((doc.origin_plane_half(), doc.framed()), (half, framed), "the planes stay the box's");
    assert_eq!(doc.bounding_sphere(other_id), doc.bounding_sphere(block_id), "an intersection fits in the smaller");
    // A union reaches as far as what it adds.
    let mut doc = Document::default();
    let block = doc.new_solid(Shape::Box { size: Vec3::ONE * 80.0 }, Transform::IDENTITY);
    let tool = doc.new_solid(long, Transform::IDENTITY);
    let ids = [block.id.body(), tool.id.body()];
    assert!(doc.commit(doc.adding(vec![block, tool])));
    let wide = doc.origin_plane_half();
    let joined = doc.combine(Op::Union, ids).unwrap();
    assert!(doc.commit(doc.adding(vec![joined])));
    assert_eq!(doc.origin_plane_half(), wide);
    assert!(wide > half);
}

#[test]
fn an_extrude_through_its_target_reaches_past_it_and_follows_it() {
    let mut doc = Document::default();
    let block = doc.new_solid(Shape::Box { size: Vec3::ONE * 10.0 }, Transform::IDENTITY);
    add(&mut doc, vec![block.clone()]);
    let body = block.id.body();
    let (sketch, region) = sketch_on_top(&mut doc, body);
    let cut = Extrude { sketch: sketch.id, regions: vec![region], from: 0.0, to: 0.0, op: Combine::With(Op::Difference, body), through: true };
    let cut = doc.new_feature(FeatureKind::Extrude(cut));
    add(&mut doc, vec![sketch, cut.clone()]);
    assert!(doc.errors().is_empty(), "{:?}", doc.errors());
    // Against the normal from the top face, past the bottom one.
    let (from, to) = doc.extent(cut.id).unwrap();
    assert_eq!(to, 0.0);
    assert!(from < -10.0, "{from}");

    // A taller box: the cut follows it down.
    let taller = Solid { source: Source::Shape(Shape::Box { size: Vec3::new(10.0, 10.0, 40.0) }), ..solid_of(&block) };
    doc.commit(Command::SetFeatures(vec![Feature { id: block.id, kind: FeatureKind::Solid(taller) }]));
    let (from, _) = doc.extent(cut.id).unwrap();
    assert!(from < -40.0, "{from}");

    // Symmetric: both ways.
    let FeatureKind::Extrude(both) = &cut.kind else { unreachable!() };
    let both = Extrude { from: -1.0, to: 1.0, ..both.clone() };
    doc.commit(Command::SetFeatures(vec![Feature { id: cut.id, kind: FeatureKind::Extrude(both.clone()) }]));
    let (from, to) = doc.extent(cut.id).unwrap();
    assert!(from < -40.0 && to > 0.0);

    // A new body runs through nothing.
    let alone = Extrude { op: Combine::New, ..both };
    doc.commit(Command::SetFeatures(vec![Feature { id: cut.id, kind: FeatureKind::Extrude(alone) }]));
    assert_eq!(doc.errors(), [(cut.id, FeatureError::ThroughNothing)]);
}

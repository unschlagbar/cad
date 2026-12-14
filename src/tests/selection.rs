use crate::doc::{BodyId, Command, Derived, Document, FeatureId, FeatureKind, Op, OriginPlane, PickMode, Selected, Selection, SketchFeature, SketchPlane, select_all};
use crate::kernel::{Element, Shape};
use crate::math::{Transform, Vec3};
use crate::sketch::{Anchor, Sketch};
use crate::tests::boolean::volume;

fn cube_at(doc: &mut Document, x: f64) -> BodyId {
    let shape = Shape::Box {
        size: Vec3::new(2.0, 2.0, 2.0),
    };
    let feature = doc.new_solid(shape, Transform::at(Vec3::new(x, 0.0, 0.0)));
    let id = feature.id.body();
    doc.commit(doc.adding(vec![feature]));
    id
}

#[test]
fn modes_pick_their_kind() {
    let body = BodyId(7);
    let (face, edge) = (Element::Face(1), Element::Edge(2));
    assert_eq!(
        PickMode::Mixed.target(body, edge),
        Some(Selected::Element(body, edge))
    );
    assert_eq!(PickMode::Faces.target(body, edge), None);
    assert_eq!(
        PickMode::Faces.target(body, face),
        Some(Selected::Element(body, face))
    );
    assert_eq!(
        PickMode::Bodies.target(body, edge),
        Some(Selected::Body(body))
    );
}

#[test]
fn replace_toggle_and_clear() {
    let mut selection = Selection::default();
    let [a, b] = [0, 1].map(|i| Selected::Body(BodyId(i)));
    assert!(selection.replace([a.clone()]));
    assert!(!selection.replace([a.clone()]));
    selection.toggle(b.clone());
    assert_eq!(selection.items(), &[a.clone(), b.clone()]);
    selection.toggle(a.clone());
    assert_eq!(selection.items(), &[b.clone()]);
    assert!(!selection.contains(&a));
    assert!(!selection.extend([b]));
    assert!(selection.clear());
    assert!(!selection.clear());
}

#[test]
fn switching_mode_keeps_what_the_mode_holds() {
    let mut selection = Selection::default();
    let body = BodyId(3);
    let face = Selected::Element(body, Element::Face(0));
    let edge = Selected::Element(body, Element::Edge(4));
    selection.replace([face, edge.clone()]);
    assert!(selection.set_mode(PickMode::Edges));
    assert_eq!(selection.items(), &[edge]);
    assert!(selection.set_mode(PickMode::Bodies));
    assert_eq!(selection.items(), &[Selected::Body(body)]);
    assert!(selection.set_mode(PickMode::Faces));
    assert!(selection.is_empty());
}

#[test]
fn removed_bodies_drop_out() {
    let mut doc = Document::default();
    let derived = Derived::new(|| {});
    let a = cube_at(&mut doc, 0.0);
    let b = cube_at(&mut doc, 5.0);
    let mut selection = Selection::default();
    selection.replace([Selected::Body(a), Selected::Element(b, Element::Vertex(3))]);
    assert!(!selection.retain(&doc, &derived));
    doc.commit(doc.removal(&[a]));
    assert!(selection.retain(&doc, &derived));
    assert_eq!(selection.bodies(), vec![b]);
    // A box has 8 vertices.
    selection.replace([Selected::Element(b, Element::Vertex(8))]);
    assert!(selection.retain(&doc, &derived));
    assert!(selection.is_empty());
}

#[test]
fn select_all_takes_every_element_of_the_kind() {
    let mut doc = Document::default();
    let derived = Derived::new(|| {});
    let a = cube_at(&mut doc, 0.0);
    let b = cube_at(&mut doc, 5.0);
    assert_eq!(
        select_all(&doc, &derived, PickMode::Mixed),
        vec![Selected::Body(a), Selected::Body(b)]
    );
    assert_eq!(select_all(&doc, &derived, PickMode::Edges).len(), 24);
    assert_eq!(select_all(&doc, &derived, PickMode::Vertices).len(), 16);
}

#[test]
fn bounds_hold_the_selected_elements() {
    let mut doc = Document::default();
    let derived = Derived::new(|| {});
    let body = cube_at(&mut doc, 10.0);
    let mut selection = Selection::default();
    assert!(selection.bounds(&doc, &derived).is_none());
    // The +Z face of a cube of edge 2 at x = 10.
    selection.replace([Selected::Element(body, Element::Face(4))]);
    let (center, radius) = selection.bounds(&doc, &derived).unwrap();
    assert!((center - Vec3::new(10.0, 0.0, 1.0)).length() < 1e-9);
    assert!((radius - 2f64.sqrt()).abs() < 1e-9);
}

/// Two overlapping cubes and their union, as a boolean of the document:
/// the first cube's body becomes the union.
fn united() -> (Document, [BodyId; 3]) {
    let mut doc = Document::default();
    let a = cube_at(&mut doc, 0.0);
    let b = cube_at(&mut doc, 1.0);
    let union = doc.combine(Op::Union, [a, b]).unwrap();
    doc.commit(doc.adding(vec![union]));
    (doc, [a, b, a])
}

#[test]
fn a_boolean_is_computed_in_the_workers() {
    let (doc, [_, _, union]) = united();
    let mut derived = Derived::new(|| {});
    assert!(derived.shown(union).is_none());
    derived.update(&doc);
    derived.wait();
    let shown = derived.shown(union).unwrap();
    // Two cubes overlapping by half: 3 x 2 x 2.
    assert!((volume(&shown.mesh) - 12.0).abs() < 1e-9);
    assert_eq!(shown.mesh.faces.len(), 12);
    assert!(!derived.failed());
}

#[test]
fn an_unchanged_recipe_is_not_computed_again() {
    let (mut doc, [_, b, union]) = united();
    let mut derived = Derived::new(|| {});
    derived.update(&doc);
    derived.wait();
    let first = derived.shown(union).unwrap().generation;
    assert!(!derived.update(&doc));
    assert!(derived.running_since().is_none());

    doc.commit(Command::SetTransforms(vec![(FeatureId(b.0), Transform::at(Vec3::new(1.5, 0.0, 0.0)))]));
    derived.update(&doc);
    derived.wait();
    let moved = derived.shown(union).unwrap().generation;
    assert_ne!(moved, first);
    // The recipe before the move is among the recent results.
    doc.undo();
    assert!(derived.update(&doc));
    assert!(derived.running_since().is_none());
    assert!((volume(&derived.shown(union).unwrap().mesh) - 12.0).abs() < 1e-9);
}

#[test]
fn the_selection_keeps_only_top_bodies() {
    let (doc, [_, b, union]) = united();
    let mut derived = Derived::new(|| {});
    derived.update(&doc);
    derived.wait();
    let mut selection = Selection::default();
    selection.replace([
        Selected::Body(b),
        Selected::Element(union, Element::Face(11)),
        Selected::Element(union, Element::Face(12)),
    ]);
    assert!(selection.retain(&doc, &derived));
    assert_eq!(selection.items(), &[Selected::Element(union, Element::Face(11))]);
    assert_eq!(
        select_all(&doc, &derived, PickMode::Mixed),
        vec![Selected::Body(union)]
    );
}

#[test]
fn an_import_takes_part_in_a_boolean() {
    let mut doc = Document::default();
    let mesh = Shape::Box { size: Vec3::ONE * 2.0 }.mesh(crate::kernel::DEFAULT_TOLERANCE);
    let triangles: Vec<[u32; 3]> = mesh.triangles.iter().map(|t| t.points).collect();
    let (mesh, report) = crate::kernel::import::import(&mesh.points, &triangles, 0.5);
    let imported = doc.new_import("cube.stl".to_string(), mesh, report);
    let a = imported.id.body();
    doc.commit(doc.adding(vec![imported]));
    let b = cube_at(&mut doc, 1.0);
    let union = doc.combine(Op::Union, [a, b]).unwrap();
    let id = a;
    doc.commit(doc.adding(vec![union]));
    let mut derived = Derived::new(|| {});
    derived.update(&doc);
    derived.wait();
    assert!((volume(&derived.shown(id).unwrap().mesh) - 12.0).abs() < 1e-9);
}

#[test]
fn regions_count_as_faces_and_go_with_their_sketch() {
    let mut doc = Document::default();
    let mut sketch = Sketch::new();
    sketch.draw_rectangle(Anchor::Free([0.0, 0.0]), Anchor::Free([4.0, 2.0])).unwrap();
    let plane = SketchPlane::Placed(Transform::IDENTITY);
    let feature = doc.new_feature(FeatureKind::Sketch(SketchFeature { plane, sketch, references: Default::default() }));
    let id = feature.id;
    doc.commit(doc.adding(vec![feature]));
    let region = Selected::Region(id, doc.regions(id)[0].name.clone());
    let derived = Derived::new(|| {});
    let mut selection = Selection::default();
    selection.replace([region.clone(), Selected::Region(id, vec![(999, true)])]);
    assert!(selection.retain(&doc, &derived), "a region the sketch lacks drops");
    assert_eq!(selection.items(), &[region.clone()]);
    assert!(selection.bodies().is_empty());
    assert!(!selection.set_mode(PickMode::Faces));
    assert!(selection.set_mode(PickMode::Edges));
    selection.set_mode(PickMode::Mixed);
    selection.replace([region]);
    doc.commit(Command::RemoveFeatures(vec![id]));
    assert!(selection.retain(&doc, &derived));
    assert!(selection.is_empty());
}

#[test]
fn origin_planes_count_as_faces_and_are_framed_whole() {
    let doc = Document::default();
    let derived = Derived::new(|| {});
    let mut selection = Selection::default();
    let plane = Selected::Plane(OriginPlane::Front);
    selection.replace([plane.clone()]);
    assert!(!selection.retain(&doc, &derived), "the planes never go");
    assert!(selection.bodies().is_empty());
    assert_eq!(selection.bounds(&doc, &derived), Some(doc.origin_plane_bounds()));
    assert!(!selection.set_mode(PickMode::Faces));
    assert!(selection.set_mode(PickMode::Bodies));
    assert!(selection.is_empty());
}

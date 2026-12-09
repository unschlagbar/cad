use crate::doc::{BodyId, Command, Document, PickMode, Selected, Selection, select_all};
use crate::kernel::{Element, Shape};
use crate::math::{Transform, Vec3};

fn cube_at(doc: &mut Document, x: f64) -> BodyId {
    let shape = Shape::Box {
        size: Vec3::new(2.0, 2.0, 2.0),
    };
    let body = doc.new_body(shape, Transform::at(Vec3::new(x, 0.0, 0.0)));
    doc.commit(Command::AddBodies(vec![body]));
    body.id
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
    assert!(selection.replace([a]));
    assert!(!selection.replace([a]));
    selection.toggle(b);
    assert_eq!(selection.items(), &[a, b]);
    selection.toggle(a);
    assert_eq!(selection.items(), &[b]);
    assert!(!selection.contains(a));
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
    selection.replace([face, edge]);
    assert!(selection.set_mode(PickMode::Edges));
    assert_eq!(selection.items(), &[edge]);
    assert!(selection.set_mode(PickMode::Bodies));
    assert_eq!(selection.items(), &[Selected::Body(body)]);
    assert!(selection.set_mode(PickMode::Faces));
    assert!(selection.is_empty());
}

#[test]
fn removed_bodies_drop_out() {
    let mut doc = Document::empty();
    let a = cube_at(&mut doc, 0.0);
    let b = cube_at(&mut doc, 5.0);
    let mut selection = Selection::default();
    selection.replace([Selected::Body(a), Selected::Element(b, Element::Vertex(3))]);
    assert!(!selection.retain(&doc));
    doc.commit(Command::RemoveBodies(vec![a]));
    assert!(selection.retain(&doc));
    assert_eq!(selection.bodies(), vec![b]);
    // A box has 8 vertices.
    selection.replace([Selected::Element(b, Element::Vertex(8))]);
    assert!(selection.retain(&doc));
    assert!(selection.is_empty());
}

#[test]
fn select_all_takes_every_element_of_the_kind() {
    let mut doc = Document::empty();
    let a = cube_at(&mut doc, 0.0);
    let b = cube_at(&mut doc, 5.0);
    assert_eq!(
        select_all(&doc, PickMode::Mixed),
        vec![Selected::Body(a), Selected::Body(b)]
    );
    assert_eq!(select_all(&doc, PickMode::Edges).len(), 24);
    assert_eq!(select_all(&doc, PickMode::Vertices).len(), 16);
}

#[test]
fn bounds_hold_the_selected_elements() {
    let mut doc = Document::empty();
    let body = cube_at(&mut doc, 10.0);
    let mut selection = Selection::default();
    assert!(selection.bounds(&doc).is_none());
    // The +Z face of a cube of edge 2 at x = 10.
    selection.replace([Selected::Element(body, Element::Face(4))]);
    let (center, radius) = selection.bounds(&doc).unwrap();
    assert!((center - Vec3::new(10.0, 0.0, 1.0)).length() < 1e-9);
    assert!((radius - 2f64.sqrt()).abs() < 1e-9);
}

use pyronyx::vk::{Extent2D, Offset2D, Rect2D};

use crate::app::extrude::ExtrudeTool;
use crate::app::sweep::SweepOp;
use crate::app::tool_input::Keys;
use crate::doc::{
    BodyId, Combine, Command, Document, Extrude, Feature, FeatureId, FeatureKind, Op, Recipe, SketchFeature, SketchPlane,
};
use crate::kernel::Shape;
use crate::math::{Transform, Vec3};
use crate::render::{OrbitCamera, Unit, ViewPreset};
use crate::sketch::{Anchor, Sketch};

fn viewport() -> Rect2D {
    Rect2D { offset: Offset2D { x: 300, y: 20 }, extent: Extent2D { width: 1200, height: 800 } }
}

fn camera(view: ViewPreset) -> OrbitCamera {
    let mut camera = OrbitCamera::default();
    camera.look(view);
    camera
}

/// Adds `sketch` on `plane` to `doc` as one step.
fn add_sketch(doc: &mut Document, plane: SketchPlane, sketch: Sketch) -> FeatureId {
    let feature = doc.new_feature(FeatureKind::Sketch(SketchFeature { plane, sketch, references: Default::default() }));
    let id = feature.id;
    assert!(doc.commit(doc.adding(vec![feature])));
    id
}

/// A document with a 4 by 2 rectangle sketched on the top plane.
fn rectangle_on_top() -> (Document, FeatureId) {
    let mut doc = Document::default();
    let mut sketch = Sketch::new();
    sketch.draw_rectangle(Anchor::Free([0.0, 0.0]), Anchor::Free([4.0, 2.0])).unwrap();
    let id = add_sketch(&mut doc, SketchPlane::Placed(Transform::IDENTITY), sketch);
    (doc, id)
}

/// A document with a box of edge 10 and a circle of radius 1 sketched on
/// its top face.
fn circle_on_a_box() -> (Document, BodyId, FeatureId) {
    let mut doc = Document::default();
    let block = doc.new_solid(Shape::Box { size: Vec3::ONE * 10.0 }, Transform::IDENTITY);
    let body = block.id.body();
    assert!(doc.commit(doc.adding(vec![block])));
    let top = (0..doc.face_count(body))
        .filter_map(|f| Some((doc.face_ref(body, f)?, doc.face_frame(body, f)?)))
        .find(|(_, frame)| frame.rotation.rotate(Vec3::Z).z > 0.5)
        .unwrap();
    let mut sketch = Sketch::new();
    sketch.add_circle(Sketch::ORIGIN, 1.0).unwrap();
    let id = add_sketch(&mut doc, SketchPlane::OnFace { face: top.0, fallback: top.1 }, sketch);
    (doc, body, id)
}

/// The tool on every region of `sketch`, seen from `view`, the cursor in
/// the viewport's middle.
fn tool(doc: &mut Document, sketch: FeatureId, view: ViewPreset) -> ExtrudeTool {
    let regions = doc.regions(sketch).iter().map(|r| r.name.clone()).collect();
    let v = viewport();
    let middle = [v.offset.x as f64 + 600.0, v.offset.y as f64 + 400.0];
    ExtrudeTool::new(doc, sketch, regions, camera(view), v, middle).unwrap()
}

fn type_value(tool: &mut ExtrudeTool, text: &str) {
    text.chars().for_each(|c| tool.typed.type_char(c));
    tool.update(Keys::default(), Unit::Mm, 1.0);
}

/// The feature a step adds.
fn added(command: Command) -> Feature {
    match command {
        Command::AddFeatures(mut added) if added.len() == 1 => added.remove(0).1,
        command => panic!("not one add: {command:?}"),
    }
}

fn extrude_of(feature: &Feature) -> &Extrude {
    match &feature.kind {
        FeatureKind::Extrude(extrude) => extrude,
        kind => panic!("not an extrude: {kind:?}"),
    }
}

/// Previews the tool's values as the app does on every input.
fn preview(doc: &mut Document, tool: &ExtrudeTool) {
    let command = tool.values.preview(doc);
    doc.preview(command);
}

#[test]
fn a_drag_previews_and_the_commit_is_one_step_that_undoes_and_redoes() {
    let (mut doc, sketch) = rectangle_on_top();
    let mut tool = tool(&mut doc, sketch, ViewPreset::Front);
    assert_eq!(tool.values.sweep.op, SweepOp::New);
    tool.update(Keys::default(), Unit::Mm, 1.0);
    preview(&mut doc, &tool);
    assert!(matches!(tool.values.preview(&doc), Command::SetFeatures(_)), "the add is previewed once, then changed");
    tool.pointer.motion(0.0, -40.0, Keys::default());
    tool.update(Keys::default(), Unit::Mm, 1.0);
    preview(&mut doc, &tool);
    tool.pointer.motion(0.0, -60.0, Keys::default());
    tool.update(Keys::default(), Unit::Mm, 1.0);
    preview(&mut doc, &tool);
    assert!(tool.values.distance > 0.0, "up in a front view is up along the top plane's normal");
    assert_eq!(doc.tops().count(), 1);

    assert!(doc.commit(tool.values.command()));
    let distance = tool.values.distance;
    let check = |doc: &Document| {
        let extrude = doc.features().iter().find(|f| matches!(f.kind, FeatureKind::Extrude(_))).map(extrude_of).unwrap();
        assert_eq!((extrude.from, extrude.to, extrude.op), (0.0, distance, Combine::New));
        assert!(doc.errors().is_empty());
        assert_eq!(doc.tops().count(), 1);
    };
    check(&doc);
    assert!(doc.undo());
    assert_eq!(doc.features().len(), 1, "one undo takes the extrude out");
    assert_eq!(doc.tops().count(), 0);
    assert!(doc.redo());
    check(&doc);
}

#[test]
fn on_a_face_the_op_joins_its_body_and_x_cuts_it() {
    let (mut doc, block, sketch) = circle_on_a_box();
    let mut tool = tool(&mut doc, sketch, ViewPreset::Front);
    assert_eq!(tool.values.sweep.op, SweepOp::Join);
    assert_eq!(extrude_of(&added(tool.values.command())).op, Combine::With(Op::Union, block));
    assert!(tool.set_op(SweepOp::Cut));
    type_value(&mut tool, "3-");
    preview(&mut doc, &tool);
    assert!(doc.commit(tool.values.command()));
    let extrude = extrude_of(doc.features().last().unwrap());
    assert_eq!((extrude.from, extrude.to, extrude.op), (-3.0, 0.0, Combine::With(Op::Difference, block)));
    assert!(doc.errors().is_empty());
    assert_eq!(doc.tops().map(|body| body.id).collect::<Vec<_>>(), [block], "the cut keeps the box's id");
    assert!(matches!(doc.body(block).unwrap().recipe, Recipe::Boolean { op: Op::Difference, .. }));
}

#[test]
fn join_takes_the_only_body_and_is_refused_without_one() {
    let (mut doc, sketch) = rectangle_on_top();
    let mut alone = tool(&mut doc, sketch, ViewPreset::Front);
    assert!(!alone.set_op(SweepOp::Join));
    assert_eq!(alone.values.sweep.op, SweepOp::New);

    let block = doc.new_solid(Shape::Box { size: Vec3::ONE * 10.0 }, Transform::IDENTITY);
    let body = block.id.body();
    assert!(doc.commit(doc.adding(vec![block])));
    let mut with_body = tool(&mut doc, sketch, ViewPreset::Front);
    assert_eq!(with_body.values.sweep.op, SweepOp::New, "a sketch on a plane makes a new body");
    assert!(with_body.set_op(SweepOp::Intersect));
    assert_eq!(extrude_of(&added(with_body.values.command())).op, Combine::With(Op::Intersection, body));
}

#[test]
fn typed_values_are_in_the_display_unit_and_symmetric_halves_them() {
    let (mut doc, sketch) = rectangle_on_top();
    let mut tool = tool(&mut doc, sketch, ViewPreset::Front);
    tool.typed.type_char('4');
    tool.update(Keys::default(), Unit::Cm, 1.0);
    assert_eq!(tool.values.distance, 40.0);
    tool.values.symmetric = true;
    let extrude = added(tool.values.command());
    assert_eq!((extrude_of(&extrude).from, extrude_of(&extrude).to), (-20.0, 20.0));
    tool.typed.type_char('-');
    tool.update(Keys::default(), Unit::Cm, 1.0);
    let extrude = added(tool.values.command());
    assert_eq!((extrude_of(&extrude).from, extrude_of(&extrude).to), (-20.0, 20.0), "symmetric ignores the sign");
}

#[test]
fn looking_along_the_normal_the_pointer_drags_up_toward_the_viewer() {
    let (mut doc, sketch) = rectangle_on_top();
    for (view, sign) in [(ViewPreset::Top, 1.0), (ViewPreset::Bottom, -1.0)] {
        let mut tool = tool(&mut doc, sketch, view);
        tool.pointer.motion(0.0, -50.0, Keys::default());
        tool.update(Keys::default(), Unit::Mm, 1.0);
        let expected = 50.0 * camera(view).world_per_pixel(viewport().extent.height, tool.pivot);
        assert!((tool.values.distance - sign * expected).abs() < 1e-9, "{view:?}: {}", tool.values.distance);
    }
}

#[test]
fn ctrl_snaps_the_dragged_distance_to_the_move_step() {
    let (mut doc, sketch) = rectangle_on_top();
    let mut tool = tool(&mut doc, sketch, ViewPreset::Front);
    tool.pointer.motion(0.0, -77.0, Keys::default());
    tool.update(Keys { snap: true, fine: false }, Unit::Mm, 1.0);
    let step = crate::app::tool_input::length_step(&camera(ViewPreset::Front), viewport(), tool.pivot, Unit::Mm, 1.0, false);
    assert!(tool.values.distance > 0.0);
    assert!((tool.values.distance / step - (tool.values.distance / step).round()).abs() < 1e-9);
}

#[test]
fn on_a_face_the_op_follows_the_drag_until_one_is_chosen() {
    let (mut doc, _, sketch) = circle_on_a_box();
    let mut tool = tool(&mut doc, sketch, ViewPreset::Front);
    type_value(&mut tool, "3-");
    assert_eq!(tool.values.sweep.op, SweepOp::Cut, "into the body cuts");
    tool.typed.clear();
    type_value(&mut tool, "3");
    assert_eq!(tool.values.sweep.op, SweepOp::Join, "out of it joins");
    assert!(tool.set_op(SweepOp::New));
    type_value(&mut tool, "-");
    assert_eq!(tool.values.sweep.op, SweepOp::New, "a chosen op stays");
}

#[test]
fn the_adjust_panel_changes_the_committed_extrude_in_place() {
    use crate::app::properties::LastOp;
    use crate::ui::Field;

    let (mut doc, block, sketch) = circle_on_a_box();
    let mut running = tool(&mut doc, sketch, ViewPreset::Front);
    type_value(&mut running, "3");
    preview(&mut doc, &running);
    assert!(doc.commit(running.values.command()));
    let op = LastOp::Extrude(running.values.clone());
    assert_eq!(op.value(Field::Op), 1.0, "join");
    let changed = op.with(Field::Distance, 7.0).unwrap().with(Field::Op, 2.0).unwrap().with(Field::Symmetric, 1.0).unwrap();
    doc.amend(changed.command());
    let extrude = extrude_of(doc.features().last().unwrap());
    assert_eq!((extrude.from, extrude.to, extrude.op), (-3.5, 3.5, Combine::With(Op::Difference, block)));
    assert!(doc.undo());
    assert!(doc.features().iter().all(|f| !matches!(f.kind, FeatureKind::Extrude(_))), "one undo takes the amended step out");

    let (mut doc, sketch) = rectangle_on_top();
    let alone = tool(&mut doc, sketch, ViewPreset::Front);
    assert!(LastOp::Extrude(alone.values.clone()).with(Field::Op, 1.0).is_err(), "join without a body");
}

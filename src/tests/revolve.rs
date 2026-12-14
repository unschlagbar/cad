use std::f64::consts::TAU;

use pyronyx::vk::{Extent2D, Offset2D, Rect2D};

use crate::app::properties::LastOp;
use crate::app::revolve::{RevolveTool, from_drag};
use crate::app::sweep::SweepOp;
use crate::app::tool_input::Keys;
use crate::doc::{Combine, Command, Document, FeatureId, FeatureKind, Revolve, SketchFeature, SketchPlane};
use crate::math::Transform;
use crate::render::{OrbitCamera, ViewPreset};
use crate::sketch::{Anchor, EntityId, Sketch};
use crate::ui::Field;

fn viewport() -> Rect2D {
    Rect2D { offset: Offset2D { x: 300, y: 20 }, extent: Extent2D { width: 1200, height: 800 } }
}

fn camera(view: ViewPreset) -> OrbitCamera {
    let mut camera = OrbitCamera::default();
    camera.look(view);
    camera
}

/// A 2 by 2 square from x = 1 on the top plane and a line through
/// `axis`, apart from it; the square's region and the line.
fn square_and_line(axis: [[f64; 2]; 2]) -> (Document, FeatureId, EntityId) {
    let mut doc = Document::default();
    let mut sketch = Sketch::new();
    sketch.draw_rectangle(Anchor::Free([1.0, 0.0]), Anchor::Free([3.0, 2.0])).unwrap();
    let (line, _) = sketch.draw_line(Anchor::Free(axis[0]), Anchor::Free(axis[1])).unwrap();
    let plane = SketchPlane::Placed(Transform::IDENTITY);
    let feature = doc.new_feature(FeatureKind::Sketch(SketchFeature { plane, sketch, references: Default::default() }));
    let id = feature.id;
    assert!(doc.commit(doc.adding(vec![feature])));
    (doc, id, line)
}

fn tool(doc: &mut Document, sketch: FeatureId, axis: EntityId, view: ViewPreset) -> RevolveTool {
    let regions = doc.regions(sketch).iter().map(|r| r.name.clone()).collect();
    let v = viewport();
    let middle = [v.offset.x as f64 + 600.0, v.offset.y as f64 + 400.0];
    RevolveTool::new(doc, sketch, regions, axis, &camera(view), v, middle, 1.0).unwrap()
}

fn revolve_of(command: Command) -> Revolve {
    match command {
        Command::AddFeatures(added) => match &added[0].1.kind {
            FeatureKind::Revolve(revolve) => revolve.clone(),
            kind => panic!("not a revolve: {kind:?}"),
        },
        command => panic!("not an add: {command:?}"),
    }
}

#[test]
fn a_drag_turns_the_full_turn_back_either_way() {
    assert_eq!(from_drag(0.0), TAU);
    assert!((from_drag(0.5) - (TAU - 0.5)).abs() < 1e-12);
    assert!((from_drag(-0.5) - (-TAU + 0.5)).abs() < 1e-12, "the other way, from the same solid");
    assert_eq!(from_drag(3.0 * TAU), -TAU, "at most a full turn the other way");
}

#[test]
fn the_revolve_starts_as_a_full_turn_and_commits_one_step() {
    let (mut doc, sketch, axis) = square_and_line([[0.0, -1.0], [0.0, 3.0]]);
    let mut tool = tool(&mut doc, sketch, axis, ViewPreset::Front);
    tool.update(Keys::default());
    assert_eq!(tool.values.angle, TAU);
    assert_eq!(tool.values.sweep.op, SweepOp::New);
    let command = tool.values.preview(&doc);
    doc.preview(command);
    assert!(tool.values.error(&doc).is_none());
    assert_eq!(doc.tops().count(), 1);
    assert!(doc.commit(tool.values.command()));
    let revolve = revolve_of(tool.values.command());
    assert_eq!((revolve.axis, revolve.angle, revolve.op), (axis, TAU, Combine::New));
    assert!(doc.errors().is_empty());
    assert!(doc.undo());
    assert_eq!(doc.tops().count(), 0, "one undo takes it out");
}

#[test]
fn typed_degrees_and_a_drag_across_the_axis_set_the_angle() {
    let (mut doc, sketch, axis) = square_and_line([[0.0, -1.0], [0.0, 3.0]]);
    let mut tool = tool(&mut doc, sketch, axis, ViewPreset::Top);
    "90".chars().for_each(|c| tool.typed.type_char(c));
    tool.update(Keys::default());
    assert!((tool.values.angle - TAU / 4.0).abs() < 1e-12);
    tool.typed.clear();
    // Seen from the top the axis (Y) runs up the screen: across it is sideways.
    tool.motion(60.0, 0.0, Keys::default());
    tool.update(Keys::default());
    assert!((tool.values.angle.abs() - (TAU - 30f64.to_radians())).abs() < 1e-9, "{}", tool.values.angle.to_degrees());
    tool.motion(3.0, 0.0, Keys::default());
    tool.update(Keys { snap: true, fine: false });
    let step = 15f64.to_radians();
    assert!((tool.values.angle / step - (tool.values.angle / step).round()).abs() < 1e-9, "Ctrl snaps to 15°");
}

#[test]
fn a_region_across_the_axis_is_an_error_of_the_preview() {
    // The line lies below the square, but its axis runs through it.
    let (mut doc, sketch, axis) = square_and_line([[2.0, -3.0], [2.0, -1.0]]);
    let tool = tool(&mut doc, sketch, axis, ViewPreset::Front);
    let command = tool.values.preview(&doc);
    doc.preview(command);
    let error = tool.values.error(&doc).expect("the region crosses the axis");
    assert!(error.contains("cross"), "{error}");
}

#[test]
fn the_adjust_panel_changes_the_committed_revolve() {
    let (mut doc, sketch, axis) = square_and_line([[0.0, -1.0], [0.0, 3.0]]);
    let running = tool(&mut doc, sketch, axis, ViewPreset::Front);
    let command = running.values.preview(&doc);
    doc.preview(command);
    assert!(doc.commit(running.values.command()));
    let op = LastOp::Revolve(running.values.clone());
    assert_eq!(op.value(Field::Angle), TAU);
    let changed = op.with(Field::Angle, TAU / 2.0).unwrap();
    doc.amend(changed.command());
    let revolve = (doc.features().iter())
        .find_map(|f| match &f.kind {
            FeatureKind::Revolve(revolve) => Some(revolve.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(revolve.angle, TAU / 2.0);
    assert!(op.with(Field::Op, 2.0).is_err(), "a cut needs a body");
}

#[test]
fn looking_along_the_axis_the_cursors_turn_drags_the_angle() {
    // From the front the view looks along Y, the axis.
    let (mut doc, sketch, axis) = square_and_line([[0.0, -1.0], [0.0, 3.0]]);
    let mut tool = tool(&mut doc, sketch, axis, ViewPreset::Front);
    assert!(tool.turns());
    tool.motion(100.0, 0.0, Keys::default());
    tool.motion(0.0, 100.0, Keys::default());
    tool.update(Keys::default());
    assert!(tool.values.angle.abs() < TAU - 0.1, "{}", tool.values.angle.to_degrees());
}

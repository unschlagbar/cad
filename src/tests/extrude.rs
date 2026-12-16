use pyronyx::vk::{Extent2D, Offset2D, Rect2D};

use crate::app::extrude::ExtrudeTool;
use crate::app::properties::LastOp;
use crate::app::pull::PullTool;
use crate::ui::Field;
use crate::app::sweep::SweepOp;
use crate::app::tool_input::Keys;
use crate::doc::{
    BodyId, Combine, Command, Document, Extrude, Feature, FeatureId, FeatureKind, Op, Recipe, SketchFeature, SketchPlane,
};
use crate::kernel::{Shape, sweep::Origin};
use crate::math::{Quat, Transform, Vec3};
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
        let expected = 50.0 * camera(view).world_per_pixel(viewport().extent.height, tool.line.pivot);
        assert!((tool.values.distance - sign * expected).abs() < 1e-9, "{view:?}: {}", tool.values.distance);
    }
}

#[test]
fn ctrl_snaps_the_dragged_distance_to_the_move_step() {
    let (mut doc, sketch) = rectangle_on_top();
    let mut tool = tool(&mut doc, sketch, ViewPreset::Front);
    tool.pointer.motion(0.0, -77.0, Keys::default());
    tool.update(Keys { snap: true, fine: false }, Unit::Mm, 1.0);
    let step = crate::app::tool_input::length_step(&camera(ViewPreset::Front), viewport(), tool.line.pivot, Unit::Mm, 1.0, false);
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

/// A face's area outside the cut, by the triangles of the result lying in
/// the plane at `height` along `normal` and facing along it.
fn area_facing(mesh: &crate::kernel::Mesh, normal: Vec3, height: f64) -> f64 {
    (0..mesh.triangles.len() as u32)
        .map(|t| mesh.corners(t))
        .filter(|corners| corners.iter().all(|p| (p.dot(normal) - height).abs() < 1e-9))
        .map(|[a, b, c]| (b - a).cross(c - a).dot(normal) / 2.0)
        .sum()
}

#[test]
fn a_cut_into_a_body_from_an_upright_sketch_leaves_no_skin_over_it() {
    for plane in crate::doc::OriginPlane::ALL {
        cut_into_the_cap(plane.frame(), &format!("{plane:?}"));
    }
}

#[test]
fn a_cut_into_a_turned_body_leaves_no_skin_over_it() {
    let turns = [(Vec3::X, 0.5), (Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7), (Vec3::new(-2.0, 0.5, 1.0).normalize(), 2.9)];
    for (axis, angle) in turns {
        let frame = Transform { translation: Vec3::new(3.7, -12.1, 5.3), rotation: Quat::from_axis_angle(axis, angle), scale: Vec3::ONE };
        cut_into_the_cap(frame, &format!("{angle} around {axis:?}"));
    }
}

#[test]
fn a_cut_into_a_turned_and_scaled_box_leaves_no_skin_over_it() {
    let mut doc = Document::default();
    let transform = Transform {
        translation: Vec3::new(-4.2, 7.9, 1.3),
        rotation: Quat::from_axis_angle(Vec3::new(0.3, -1.0, 0.6).normalize(), 1.1),
        scale: Vec3::new(1.5, 1.0, 0.7),
    };
    let block = doc.new_solid(Shape::Box { size: Vec3::ONE * 20.0 }, transform);
    let body = block.id.body();
    assert!(doc.commit(doc.adding(vec![block])));
    let top = transform.matrix().transform_point(Vec3::new(0.0, 0.0, 10.0));
    cut_into(doc, body, transform.rotation.rotate(Vec3::Z), top, 30.0 * 20.0, "a turned box");
}

/// A block extruded from a sketch placed by `frame`, cut into by
/// `cut_into`.
fn cut_into_the_cap(frame: Transform, case: &str) {
    let mut doc = Document::default();
    let mut sketch = Sketch::new();
    sketch.draw_rectangle(Anchor::Free([0.0, 0.0]), Anchor::Free([40.0, 30.0])).unwrap();
    let profile = add_sketch(&mut doc, SketchPlane::Placed(frame), sketch);
    let regions = doc.regions(profile).iter().map(|r| r.name.clone()).collect();
    let solid = doc.new_feature(FeatureKind::Extrude(Extrude { sketch: profile, regions, from: 0.0, to: 10.0, op: Combine::New, through: false }));
    let body = solid.id.body();
    assert!(doc.commit(doc.adding(vec![solid])));
    let middle = frame.matrix().transform_point(Vec3::new(20.0, 15.0, 10.0));
    cut_into(doc, body, frame.rotation.rotate(Vec3::Z), middle, 1200.0, case);
}

/// A circle at `middle` on the face of `body` facing `normal`, cut 3 deep:
/// the cut leaves a solid, and the face keeps all its `area` but the
/// circle's.
fn cut_into(mut doc: Document, body: BodyId, normal: Vec3, middle: Vec3, area: f64, case: &str) {
    let cap = (0..doc.face_count(body))
        .filter_map(|f| Some((doc.face_ref(body, f)?, doc.face_frame(body, f)?)))
        .find(|(_, frame)| frame.rotation.rotate(Vec3::Z).dot(normal) > 0.5)
        .unwrap();
    let local = cap.1.matrix().inverse().unwrap().transform_point(middle);
    let mut circle = Sketch::new();
    let center = circle.add_point([local.x, local.y]);
    circle.add_circle(center, 5.0).unwrap();
    let hole = add_sketch(&mut doc, SketchPlane::OnFace { face: cap.0, fallback: cap.1 }, circle);
    let regions: Vec<_> = doc.regions(hole).iter().map(|r| r.name.clone()).collect();
    let disc = doc.regions(hole)[0].filled.clone();
    let cut = Extrude { sketch: hole, regions, from: -3.0, to: 0.0, op: Combine::With(Op::Difference, body), through: false };
    let cut = doc.new_feature(FeatureKind::Extrude(cut));
    assert!(doc.commit(doc.adding(vec![cut])));
    assert!(doc.errors().is_empty(), "{:?}", doc.errors());

    let mut derived = crate::doc::Derived::new(|| {});
    derived.update(&doc);
    derived.wait();
    let mesh = &derived.shown(body).unwrap().mesh;
    let triangles: Vec<[u32; 3]> = mesh.triangles.iter().map(|t| t.points).collect();
    let check = crate::kernel::soup::check(&mesh.points, &triangles);
    assert!(check.solid(), "{case}: {check:?}");
    let hole_area: f64 = (disc.triangles.iter())
        .map(|t| t.map(|i| disc.points[i as usize]))
        .map(|[a, b, c]| ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) / 2.0)
        .sum();
    let left = area_facing(mesh, normal, middle.dot(normal));
    assert!((left - (area - hole_area)).abs() < 1e-6, "{case}: {left} left of the cap");
}

#[test]
fn a_picked_body_is_the_one_the_op_takes() {
    let (mut doc, sketch) = rectangle_on_top();
    let blocks: Vec<Feature> = [0.0, 30.0]
        .map(|x| doc.new_solid(Shape::Box { size: Vec3::ONE * 10.0 }, Transform::at(Vec3::new(x, 0.0, 0.0))))
        .into();
    let second = blocks[1].id.body();
    assert!(doc.commit(doc.adding(blocks)));
    let mut tool = tool(&mut doc, sketch, ViewPreset::Front);
    assert_eq!(tool.values.sweep.combine(), Combine::New, "two bodies and none under the sketch");
    tool.values.sweep.take_body(second).unwrap();
    assert_eq!(tool.values.sweep.op, SweepOp::Join, "only a combining op takes a body");
    assert!(tool.set_op(SweepOp::Cut));
    assert_eq!(extrude_of(&added(tool.values.command())).op, Combine::With(Op::Difference, second));
    let own = match tool.values.command() {
        Command::AddFeatures(added) => added[0].1.id.body(),
        _ => unreachable!(),
    };
    assert!(tool.values.sweep.take_body(own).is_err());
}

#[test]
fn through_runs_past_the_body_and_the_panel_shows_how_far() {
    let (mut doc, block, sketch) = circle_on_a_box();
    let mut tool = tool(&mut doc, sketch, ViewPreset::Front);
    assert!(tool.set_op(SweepOp::Cut));
    tool.values.set_through(true).unwrap();
    assert!(tool.values.makes_something(), "through needs no length");
    preview(&mut doc, &tool);
    assert!(doc.commit(tool.values.command()));
    assert!(doc.errors().is_empty(), "{:?}", doc.errors());
    let mut values = tool.values.clone();
    values.follow(&doc);
    assert!(values.distance < -10.0, "into the box, past its far side: {}", values.distance);
    let mut derived = crate::doc::Derived::new(|| {});
    derived.update(&doc);
    derived.wait();
    let mesh = &derived.shown(block).unwrap().mesh;
    let triangles: Vec<[u32; 3]> = mesh.triangles.iter().map(|t| t.points).collect();
    assert!(crate::kernel::soup::check(&mesh.points, &triangles).solid());
    let removed = 1000.0 - crate::tests::boolean::volume(mesh);
    assert!((removed / (std::f64::consts::PI * 10.0) - 1.0).abs() < 0.002, "a hole all the way through: {removed}");

    let op = LastOp::Extrude(values);
    let LastOp::Extrude(typed) = op.with(Field::Distance, -4.0).unwrap() else { unreachable!() };
    assert!(!typed.through, "a typed distance runs by it again");
    let LastOp::Extrude(mut new) = op.with(Field::Op, 0.0).unwrap() else { unreachable!() };
    assert!(!new.through, "a new body runs through nothing");
    assert!(new.set_through(true).is_err());
    assert_eq!(extrude_of(doc.features().last().unwrap()).op, Combine::With(Op::Difference, block));
}

/// A rectangle on the top plane extruded from `from` to `to` as one step,
/// with the extrude's id.
fn extruded(from: f64, to: f64) -> (Document, FeatureId) {
    let (mut doc, sketch) = rectangle_on_top();
    let regions = doc.regions(sketch).iter().map(|r| r.name.clone()).collect();
    let extrude = doc.new_feature(FeatureKind::Extrude(Extrude { sketch, regions, from, to, op: Combine::New, through: false }));
    let id = extrude.id;
    assert!(doc.commit(doc.adding(vec![extrude])));
    (doc, id)
}

fn pulling(doc: &Document, extrude: FeatureId, cap: Origin) -> Result<ExtrudeTool, &'static str> {
    let v = viewport();
    let middle = [v.offset.x as f64 + 600.0, v.offset.y as f64 + 400.0];
    ExtrudeTool::pulling(doc, extrude, cap, camera(ViewPreset::Front), v, middle)
}

fn extent(doc: &Document, id: FeatureId) -> (f64, f64) {
    let extrude = extrude_of(doc.feature(id).unwrap());
    (extrude.from, extrude.to)
}

/// How far the pointer's motion up by `pixels` drags along the top plane's
/// normal, seen from the front.
fn drag_up(pixels: f64) -> f64 {
    let (mut doc, sketch) = rectangle_on_top();
    let mut fresh = tool(&mut doc, sketch, ViewPreset::Front);
    fresh.pointer.motion(0.0, -pixels, Keys::default());
    fresh.update(Keys::default(), Unit::Mm, 1.0);
    fresh.values.distance
}

#[test]
fn pulling_a_cap_moves_it_with_the_pointer_and_edits_the_extrude_in_one_step() {
    let (mut doc, id) = extruded(0.0, 5.0);
    let mut pull = pulling(&doc, id, Origin::End).unwrap();
    assert_eq!(pull.values.distance, 5.0);
    assert!((pull.line.pivot.z - 5.0).abs() < 1e-12, "the tool reads at the cap");
    pull.pointer.motion(0.0, -50.0, Keys::default());
    pull.update(Keys::default(), Unit::Mm, 1.0);
    preview(&mut doc, &pull);
    assert!(matches!(pull.values.preview(&doc), Command::SetFeatures(_)), "the extrude is there: it is changed");
    let moved = drag_up(50.0);
    assert!(moved > 0.0);
    assert!((extent(&doc, id).1 - (5.0 + moved)).abs() < 1e-9);
    type_value(&mut pull, "8");
    preview(&mut doc, &pull);
    assert!(matches!(pull.values.command(), Command::SetFeatures(_)));
    assert!(doc.commit(pull.values.command()));
    assert_eq!(extent(&doc, id), (0.0, 8.0));
    assert_eq!(doc.features().len(), 2, "nothing added");

    // The adjust panel amends the edit, and one undo brings the old extent back.
    let op = LastOp::Extrude(pull.values.clone()).with(Field::Distance, 3.0).unwrap();
    doc.amend(op.command());
    assert_eq!(extent(&doc, id), (0.0, 3.0));
    assert!(doc.undo());
    assert_eq!(extent(&doc, id), (0.0, 5.0));
}

#[test]
fn a_symmetric_extrude_keeps_both_caps_following() {
    let moved = drag_up(40.0);
    for (cap, way) in [(Origin::End, 1.0), (Origin::Start, -1.0)] {
        let (mut doc, id) = extruded(-3.0, 3.0);
        let mut pull = pulling(&doc, id, cap).unwrap();
        assert!(pull.values.symmetric);
        pull.pointer.motion(0.0, -40.0, Keys::default());
        pull.update(Keys::default(), Unit::Mm, 1.0);
        preview(&mut doc, &pull);
        let half = 3.0 + way * moved;
        let (from, to) = extent(&doc, id);
        assert!((from + half).abs() < 1e-9 && (to - half).abs() < 1e-9, "{cap:?}: {from} to {to}");
    }
}

#[test]
fn a_cap_on_the_sketch_and_an_extrude_through_its_target_are_not_pulled() {
    let (doc, id) = extruded(0.0, 5.0);
    assert!(pulling(&doc, id, Origin::Start).is_err(), "the cap on the sketch's plane");
    let (doc, id) = extruded(-5.0, 0.0);
    assert!(pulling(&doc, id, Origin::End).is_err());
    assert!(pulling(&doc, id, Origin::Start).is_ok());

    let (mut doc, _, sketch) = circle_on_a_box();
    let mut through = tool(&mut doc, sketch, ViewPreset::Front);
    assert!(through.set_op(SweepOp::Cut));
    through.values.set_through(true).unwrap();
    preview(&mut doc, &through);
    assert!(doc.commit(through.values.command()));
    assert!(pulling(&doc, through.values.sweep.id(), Origin::End).is_err());
}

/// A 4 by 2 rectangle from the origin with its width dimensioned, extruded
/// 5 up as a new body: the document, the body, the sketch, the width's
/// dimension and the face swept from the rectangle's side at `x`.
fn dimensioned_block(x: f64) -> (Document, BodyId, FeatureId, crate::sketch::ConstraintId, u32) {
    let mut sketch = Sketch::new();
    sketch.draw_rectangle(Anchor::Point(Sketch::ORIGIN), Anchor::Free([4.0, 2.0])).unwrap();
    let line_where = |sketch: &Sketch, test: &dyn Fn([f64; 2], [f64; 2]) -> bool| {
        (sketch.entities())
            .find_map(|(id, e)| match *e {
                crate::sketch::Entity::Line { start, end } => test(sketch.point(start)?, sketch.point(end)?).then_some(id),
                _ => None,
            })
            .unwrap()
    };
    let bottom = line_where(&sketch, &|a, b| a[1] == 0.0 && b[1] == 0.0);
    let width = sketch.constrain(crate::sketch::Constraint::Length { line: bottom, value: 4.0 }).unwrap();
    let side = line_where(&sketch, &|a, b| a[0] == x && b[0] == x);
    let mut doc = Document::default();
    let id = add_sketch(&mut doc, SketchPlane::Placed(Transform::IDENTITY), sketch);
    let regions = doc.regions(id).iter().map(|r| r.name.clone()).collect();
    let extrude = doc.new_feature(FeatureKind::Extrude(Extrude { sketch: id, regions, from: 0.0, to: 5.0, op: Combine::New, through: false }));
    let body = extrude.id.body();
    assert!(doc.commit(doc.adding(vec![extrude])));
    let face = (0..doc.face_count(body))
        .find(|&f| doc.face_ref(body, f).is_some_and(|r| r.face == crate::doc::FaceKey::Swept(Origin::Side(side.0))))
        .unwrap();
    (doc, body, id, width, face)
}

fn width(doc: &Document, sketch: FeatureId, width: crate::sketch::ConstraintId) -> f64 {
    doc.sketch(sketch).unwrap().constraint(width).unwrap().value().unwrap()
}

#[test]
fn pulling_a_side_drags_the_dimension_that_places_it_in_one_step() {
    let (mut doc, body, sketch, dimension, face) = dimensioned_block(4.0);
    let v = viewport();
    let middle = [v.offset.x as f64 + 600.0, v.offset.y as f64 + 400.0];
    let mut pull = PullTool::new(&doc, body, face, camera(ViewPreset::Front), v, middle).unwrap();
    assert_eq!(pull.placing.constraint, dimension);
    assert!((pull.line.direction - Vec3::X).length() < 1e-12, "the side faces +X");
    pull.pointer.motion(30.0, 0.0, Keys::default());
    pull.update(Keys::default(), Unit::Mm, 1.0);
    doc.preview(pull.command());
    let moved = 30.0 * camera(ViewPreset::Front).world_per_pixel(v.extent.height, pull.line.pivot);
    assert!((width(&doc, sketch, dimension) - (4.0 + moved)).abs() < 1e-6, "the side follows the pointer");
    pull.typed.type_char('7');
    pull.update(Keys::default(), Unit::Mm, 1.0);
    doc.preview(pull.command());
    assert!(doc.commit(pull.command()));
    assert_eq!(width(&doc, sketch, dimension), 7.0);
    assert!(doc.errors().is_empty());
    assert!(doc.undo());
    assert_eq!(width(&doc, sketch, dimension), 4.0, "one step");

    // A value the sketch cannot take keeps the last one and says why.
    let mut pull = PullTool::new(&doc, body, face, camera(ViewPreset::Front), v, middle).unwrap();
    pull.typed.type_char('-');
    pull.typed.type_char('2');
    pull.update(Keys::default(), Unit::Mm, 1.0);
    assert!(pull.error.is_some());
    assert_eq!(pull.value, 4.0);
}

#[test]
fn a_side_no_dimension_places_is_not_pulled() {
    let (doc, id) = extruded(0.0, 5.0);
    let body = id.body();
    let side = (0..doc.face_count(body))
        .find(|&f| matches!(doc.face_ref(body, f).map(|r| r.face), Some(crate::doc::FaceKey::Swept(Origin::Side(_)))))
        .unwrap();
    let v = viewport();
    assert!(PullTool::new(&doc, body, side, camera(ViewPreset::Front), v, [900.0, 420.0]).is_err());
}

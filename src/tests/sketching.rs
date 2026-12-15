use std::time::{Duration, Instant};

use crate::app::sketching::{Clicked, SketchMode, SketchTool, Tool};
use crate::doc::{Document, FaceKey, FaceRef, FeatureId, FeatureKind, ModelRef, SketchPlane};
use crate::math::Transform;
use crate::sketch::{Constraint, ConstraintKind, Entity, EntityId, Item, Reference, Refused, Sketch};

const REACH: f64 = 0.2;

fn new_sketch(doc: &Document) -> SketchMode {
    SketchMode::new(doc, None, SketchPlane::Placed(Transform::IDENTITY), Transform::IDENTITY)
}

/// Moves the cursor to `at` and clicks; commits what the click finished.
fn click(doc: &mut Document, mode: &mut SketchMode, at: [f64; 2]) -> bool {
    mode.hover(Some(at), REACH, None);
    let Clicked::Done(sketch) = mode.click(false, Instant::now()) else { return false };
    let command = mode.command(doc, sketch);
    assert!(doc.commit(command));
    assert!(mode.refresh(doc));
    true
}

fn sketch_of(doc: &Document, mode: &SketchMode) -> Sketch {
    match &doc.feature(mode.feature.unwrap()).unwrap().kind {
        FeatureKind::Sketch(feature) => feature.sketch.clone(),
        _ => panic!("not a sketch"),
    }
}

fn lines(sketch: &Sketch) -> usize {
    sketch.entities().filter(|(_, e)| matches!(e, Entity::Line { .. })).count()
}

#[test]
fn a_new_sketch_becomes_a_feature_with_its_first_curve() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    mode.set_tool(Some(Tool::Draw(SketchTool::Line)));
    assert!(!click(&mut doc, &mut mode, [1.0, 1.0]));
    assert!(doc.features().is_empty());
    // The line to the cursor shows before the second click.
    mode.hover(Some([5.0, 1.05]), REACH, None);
    assert_eq!(lines(mode.shown()), 1);
    assert!(click(&mut doc, &mut mode, [5.0, 1.05]));
    assert_eq!(doc.features().len(), 1);
    assert_eq!(doc.history().last().map(|(c, _)| c.to_string()).as_deref(), Some("Sketch"));
    // Chained: the next line starts at the last end and comes out upright.
    assert!(click(&mut doc, &mut mode, [5.02, 4.0]));
    let sketch = sketch_of(&doc, &mode);
    assert_eq!(lines(&sketch), 2);
    assert_eq!(sketch.constraints().filter(|(_, c)| matches!(c, Constraint::Horizontal(_) | Constraint::Vertical(_))).count(), 2);
    // Esc ends the curve, the tool, then the sketch.
    assert!(mode.back());
    assert!(mode.back());
    assert!(!mode.back());
}

#[test]
fn a_rectangle_snapped_to_the_origin_is_one_step() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    mode.set_tool(Some(Tool::Draw(SketchTool::Rectangle)));
    click(&mut doc, &mut mode, [0.05, -0.05]);
    assert!(click(&mut doc, &mut mode, [4.0, 3.0]));
    let sketch = sketch_of(&doc, &mode);
    assert_eq!(lines(&sketch), 4);
    assert_eq!(sketch.profiles().len(), 1);
    // Snapped to the origin: only the far corner is free.
    assert_eq!(sketch.freedom().free, 2);
    assert!(doc.undo());
    assert!(!mode.refresh(&doc), "undone past its first curve, the sketch is gone");
}

#[test]
fn a_dragged_point_moves_and_a_selected_line_is_deleted() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    mode.set_tool(Some(Tool::Draw(SketchTool::Line)));
    click(&mut doc, &mut mode, [1.0, 1.0]);
    click(&mut doc, &mut mode, [4.0, 3.0]);
    mode.set_tool(None);
    mode.hover(Some([4.0, 3.0]), REACH, None);
    assert!(mode.start_drag());
    let moved = mode.drag_to([6.0, 2.0]).unwrap();
    let command = mode.command(&mut doc, moved);
    doc.commit(command);
    mode.end_drag(&doc);
    let sketch = sketch_of(&doc, &mode);
    assert!(sketch.entities().any(|(_, e)| *e == Entity::Point { at: [6.0, 2.0] }));
    // A click on the line selects it; deleting takes its points too.
    mode.hover(Some([3.5, 1.5]), REACH, None);
    mode.click(false, Instant::now());
    assert_eq!(mode.selected.len(), 1);
    let removed = mode.removing_selected().unwrap();
    assert_eq!(removed.entities().count(), 1, "only the origin is left");
}

#[test]
fn a_drag_shows_where_the_point_is_before_the_release() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    mode.set_tool(Some(Tool::Draw(SketchTool::Line)));
    click(&mut doc, &mut mode, [1.0, 1.0]);
    click(&mut doc, &mut mode, [4.0, 3.0]);
    mode.set_tool(None);
    mode.hover(Some([4.0, 3.0]), REACH, None);
    assert!(mode.start_drag());
    mode.drag_to([6.0, 2.0]).unwrap();
    assert!(mode.shown().entities().any(|(_, e)| *e == Entity::Point { at: [6.0, 2.0] }));
}

#[test]
fn a_dimension_takes_the_value_typed_and_a_double_click_types_it_again() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    mode.set_tool(Some(Tool::Draw(SketchTool::Line)));
    click(&mut doc, &mut mode, [1.0, 1.0]);
    click(&mut doc, &mut mode, [4.0, 1.0]);
    mode.set_tool(None);
    mode.hover(Some([2.5, 1.0]), REACH, None);
    let line = match mode.hovered {
        Some(Item::Entity(line)) => line,
        other => panic!("{other:?}"),
    };
    mode.click(false, Instant::now());
    mode.dimensioned().unwrap().unwrap();
    let (constraint, typed) = mode.editing().unwrap();
    assert_eq!((constraint.clone(), typed), (Constraint::Length { line, value: 3.0 }, None), "the value shows selected");
    mode.type_text("4");
    mode.backspace();
    mode.type_text("5");
    assert_eq!(mode.editing().unwrap().1, Some("5"), "the first key replaced it");
    let steps = doc.history().count();
    let sketch = mode.finish_editing(Some(5.0)).unwrap().unwrap();
    let command = mode.command(&mut doc, sketch);
    doc.commit(command);
    mode.refresh(&doc);
    assert_eq!(doc.history().count(), steps + 1, "the dimension and its value are one step");
    assert!(sketch_of(&doc, &mode).constraints().any(|(_, c)| *c == Constraint::Length { line, value: 5.0 }));
    // Its mark under the cursor, clicked twice: typing again.
    let id = sketch_of(&doc, &mode).constraints().find(|(_, c)| c.value().is_some()).unwrap().0;
    let now = Instant::now();
    mode.hover(Some([9.0, 9.0]), REACH, Some((id, None)));
    mode.click(false, now);
    assert!(mode.editing().is_none());
    mode.click(false, now + Duration::from_millis(200));
    assert!(mode.editing().is_some());
    assert!(mode.back(), "Esc keeps the value");
    assert!(mode.editing().is_none());
    // The dimension, selected, is deleted alone; the line stays.
    mode.click(false, now + Duration::from_secs(2));
    let without = mode.removing_selected().unwrap();
    assert_eq!(without.constraints().filter(|(_, c)| c.value().is_some()).count(), 0);
    assert!(without.entity(line).is_some());
}

#[test]
fn a_selection_is_constrained_as_offered() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    mode.set_tool(Some(Tool::Draw(SketchTool::Line)));
    click(&mut doc, &mut mode, [1.0, 1.0]);
    click(&mut doc, &mut mode, [4.0, 3.0]);
    mode.set_tool(None);
    mode.hover(Some([2.5, 2.0]), REACH, None);
    mode.click(false, Instant::now());
    let offered = mode.offered();
    assert_eq!(offered.iter().map(Constraint::name).collect::<Vec<_>>(), ["Horizontal", "Vertical"]);
    let sketch = mode.constrained(offered[0].clone()).unwrap();
    assert!(sketch.constraints().any(|(_, c)| matches!(c, Constraint::Horizontal(_))));
    assert!(mode.selected.is_empty());
}

/// A face of no feature: the mode only keeps what references name.
fn face(index: u32) -> FaceRef {
    FaceRef { feature: FeatureId(900), solid: 0, face: FaceKey::Index(index) }
}

fn references_of(doc: &Document, mode: &SketchMode) -> Vec<(EntityId, ModelRef)> {
    match &doc.feature(mode.feature.unwrap()).unwrap().kind {
        FeatureKind::Sketch(feature) => feature.references.iter().map(|(&id, &m)| (id, m)).collect(),
        _ => panic!("not a sketch"),
    }
}

#[test]
fn a_line_drawn_from_an_edge_to_a_corner_of_the_model_is_constrained_to_them() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    let (edge, corner, other) = (ModelRef::Section(face(0)), ModelRef::Corner(face(0), face(2)), ModelRef::Section(face(1)));
    mode.set_model(vec![
        (edge, Reference::Line([-1.0, 1.0], [1.0, 1.0])),
        (corner, Reference::Point([1.0, 1.0])),
        (other, Reference::Line([-1.0, -1.0], [-1.0, 1.0])),
    ]);
    mode.set_tool(Some(Tool::Draw(SketchTool::Line)));
    // On the edge, away from its ends: a place on it.
    mode.hover(Some([0.3, 1.06]), REACH, None);
    let (at, snapped) = mode.cursor.unwrap();
    assert!(snapped && (at[0] - 0.3).abs() < 1e-12 && (at[1] - 1.0).abs() < 1e-12, "{at:?}");
    // Near the edge's end: the corner, not the edge's handle.
    mode.hover(Some([0.95, 1.05]), REACH, None);
    assert_eq!(mode.cursor, Some(([1.0, 1.0], true)));
    // Away from both, the cursor stays where it is.
    mode.hover(Some([0.3, 1.5]), REACH, None);
    assert_eq!(mode.cursor, Some(([0.3, 1.5], false)));

    click(&mut doc, &mut mode, [0.3, 1.06]);
    click(&mut doc, &mut mode, [0.0, 0.0]);
    click(&mut doc, &mut mode, [0.95, 1.05]);
    let sketch = sketch_of(&doc, &mode);
    // The edge and the corner are kept with what they are; the unused edge is not.
    let references = references_of(&doc, &mode);
    assert_eq!(references.iter().map(|(_, m)| *m).collect::<Vec<_>>(), [edge, corner]);
    let (edge_id, corner_id) = (references[0].0, references[1].0);
    let on_edge = sketch.constraints().any(|(_, c)| matches!(*c, Constraint::PointOnLine(_, l) if l == edge_id));
    assert!(on_edge, "{:?}", sketch.constraints().collect::<Vec<_>>());
    let from_corner = sketch.entities().any(|(_, e)| matches!(*e, Entity::Line { end, .. } if end == corner_id));
    assert!(from_corner);
    // Nothing of the model shown is lost: the next commit offers it again.
    assert!(mode.shown().references().count() >= 3);
}

#[test]
fn a_label_is_dragged_and_a_press_that_stays_is_a_click() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    mode.set_tool(Some(Tool::Draw(SketchTool::Line)));
    click(&mut doc, &mut mode, [1.0, 1.0]);
    click(&mut doc, &mut mode, [4.0, 1.0]);
    mode.set_tool(None);
    mode.hover(Some([2.5, 1.0]), REACH, None);
    mode.click(false, Instant::now());
    mode.dimensioned().unwrap().unwrap();
    let sketch = mode.finish_editing(None).unwrap().unwrap();
    let command = mode.command(&mut doc, sketch);
    doc.commit(command);
    mode.refresh(&doc);
    let id = sketch_of(&doc, &mode).constraints().find(|(_, c)| c.value().is_some()).unwrap().0;
    // Pressed on the label standing at (2.5, 1.3), a little off its middle.
    mode.hover(Some([2.6, 1.3]), REACH, Some((id, Some([2.5, 1.3]))));
    assert!(mode.start_drag());
    assert!(mode.drag_to([2.62, 1.3]).is_none(), "not yet a drag");
    assert!(!mode.drag_moved());
    let moved = mode.drag_to([3.1, 2.0]).unwrap();
    assert_eq!(mode.drag_at(), Some([3.1, 2.0]), "a hover there again has nothing to move");
    let at = moved.label(id).unwrap();
    assert!((at[0] - 3.0).abs() < 1e-9 && (at[1] - 2.0).abs() < 1e-9, "{at:?}");
    assert!(!mode.drags_point());
    // A press on the line that never moves selects it.
    mode.end_drag(&doc);
    mode.hover(Some([2.0, 1.0]), REACH, None);
    assert!(!mode.start_drag(), "a line is not dragged");
    mode.hover(Some([4.0, 1.0]), REACH, None);
    assert!(mode.start_drag());
    assert!(!mode.drag_moved());
}

#[test]
fn a_point_lines_up_with_the_points_it_is_level_with_or_upright_from() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    mode.set_tool(Some(Tool::Draw(SketchTool::Circle)));
    click(&mut doc, &mut mode, [2.0, 4.0]);
    click(&mut doc, &mut mode, [2.5, 4.0]);
    mode.set_tool(Some(Tool::Draw(SketchTool::Line)));
    click(&mut doc, &mut mode, [1.0, 1.0]);
    // Level with the line's start, upright from the circle's centre: both guides.
    mode.hover(Some([2.1, 1.1]), REACH, None);
    let (at, snapped) = mode.cursor.unwrap();
    assert!(snapped && at == [2.0, 1.0], "{at:?}");
    assert_eq!(mode.edited().guides, [[2.0, 4.0], [1.0, 1.0]]);
    // The line drawn there is level, and so constrained.
    click(&mut doc, &mut mode, [2.1, 1.1]);
    let sketch = sketch_of(&doc, &mode);
    assert!(sketch.constraints().any(|(_, c)| matches!(c, Constraint::Horizontal(_))));
    // Away from every point, no guide.
    mode.hover(Some([5.0, 7.0]), REACH, None);
    assert!(mode.edited().guides.is_empty());
}

/// Two lines drawn apart, committed, the second slanted.
fn two_lines(doc: &mut Document, mode: &mut SketchMode) -> (EntityId, EntityId) {
    mode.set_tool(Some(Tool::Draw(SketchTool::Line)));
    for at in [[0.0, 0.0], [4.0, 0.0]] {
        click(doc, mode, at);
    }
    mode.back();
    for at in [[0.0, 3.0], [3.0, 5.0]] {
        click(doc, mode, at);
    }
    mode.set_tool(None);
    let sketch = sketch_of(doc, mode);
    let mut ids = sketch.entities().filter(|(_, e)| matches!(e, Entity::Line { .. })).map(|(id, _)| id);
    (ids.next().unwrap(), ids.next().unwrap())
}

#[test]
fn a_constraint_button_applies_to_a_selection_that_makes_it() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    let (_, slanted) = two_lines(&mut doc, &mut mode);
    mode.selected = vec![Item::Entity(slanted)];
    let Some(Ok(sketch)) = mode.start_constraint(ConstraintKind::Horizontal) else { panic!("not applied") };
    assert!(sketch.constraints().any(|(_, c)| *c == Constraint::Horizontal(slanted)));
    assert!(mode.tool.is_none());
    assert!(mode.selected.is_empty());
}

#[test]
fn a_constraint_tool_applies_once_the_picks_make_it_and_stays() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    let (level, slanted) = two_lines(&mut doc, &mut mode);
    assert!(mode.start_constraint(ConstraintKind::Parallel).is_none());
    assert_eq!(mode.tool, Some(Tool::Constrain(ConstraintKind::Parallel)));
    // The middle of each line, away from its points.
    mode.hover(Some([2.0, 0.0]), REACH, None);
    assert!(matches!(mode.click(false, Instant::now()), Clicked::Nothing));
    assert_eq!(mode.selected, [Item::Entity(level)]);
    mode.hover(Some([1.5, 4.0]), REACH, None);
    let Clicked::Done(sketch) = mode.click(false, Instant::now()) else { panic!("not applied") };
    assert!(sketch.constraints().any(|(_, c)| matches!(*c, Constraint::Parallel(a, b) if [a, b] == [level, slanted] || [a, b] == [slanted, level])));
    assert!(mode.selected.is_empty());
    assert_eq!(mode.tool, Some(Tool::Constrain(ConstraintKind::Parallel)));
    // A point is no part of a parallel: the picks start over, and say so.
    mode.hover(Some([0.0, 0.0]), REACH, None);
    assert!(matches!(mode.click(false, Instant::now()), Clicked::Wrong(ConstraintKind::Parallel)));
    assert!(mode.selected.is_empty());
    // The same button again ends the tool.
    assert!(mode.start_constraint(ConstraintKind::Parallel).is_none());
    assert!(mode.tool.is_none());
}

#[test]
fn a_click_inside_a_region_selects_it_when_nothing_nearer_is_there() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    mode.set_tool(Some(Tool::Draw(SketchTool::Rectangle)));
    click(&mut doc, &mut mode, [10.0, 10.0]);
    assert!(click(&mut doc, &mut mode, [14.0, 13.0]));
    let name = doc.regions(mode.feature.unwrap())[0].name.clone();
    // A drawing tool places points inside it.
    mode.hover(Some([12.0, 11.5]), REACH, None);
    assert_eq!(mode.hovered, None);
    mode.set_tool(None);
    mode.hover(Some([12.0, 11.5]), REACH, None);
    assert_eq!(mode.hovered, Some(Item::Region(name.clone())));
    mode.click(false, Instant::now());
    assert_eq!(mode.selected, [Item::Region(name)]);
    // Its side, within reach, comes first.
    mode.hover(Some([12.0, 10.05]), REACH, None);
    assert!(matches!(mode.hovered, Some(Item::Entity(_))));
}

#[test]
fn q_makes_the_selected_curves_construction_as_one_step() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    mode.set_tool(Some(Tool::Draw(SketchTool::Rectangle)));
    click(&mut doc, &mut mode, [0.0, 0.0]);
    assert!(click(&mut doc, &mut mode, [4.0, 3.0]));
    mode.set_tool(None);
    assert!(mode.toggling_construction().is_none(), "nothing selected");
    mode.hover(Some([2.0, 0.0]), REACH, None);
    mode.click(false, Instant::now());
    let sketch = mode.toggling_construction().unwrap();
    let steps = doc.history().count();
    let command = mode.command(&mut doc, sketch);
    assert!(doc.commit(command));
    assert!(mode.refresh(&doc));
    assert_eq!(doc.history().count(), steps + 1);
    let sketch = sketch_of(&doc, &mode);
    assert_eq!(sketch.construction().count(), 1);
    assert!(sketch.profiles().is_empty(), "the rectangle is open without its side");
}

#[test]
fn a_new_dimension_measures_as_the_pointer_lies_beside_above_or_along() {
    // A roof's slope from a corner to its tip.
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    mode.set_tool(Some(Tool::Draw(SketchTool::Line)));
    click(&mut doc, &mut mode, [1.0, 1.0]);
    click(&mut doc, &mut mode, [3.0, 4.0]);
    mode.set_tool(None);
    mode.hover(Some([2.0, 2.5]), REACH, None);
    mode.click(false, Instant::now());
    let steps = doc.history().count();
    mode.dimensioned().unwrap().unwrap();
    assert!(matches!(mode.editing().unwrap().0, Constraint::Length { .. }), "along it until the pointer moves");
    mode.hover(Some([6.0, 2.5]), REACH, None);
    assert!(matches!(*mode.editing().unwrap().0, Constraint::AxisDistance { vertical: true, value, .. } if (value - 3.0).abs() < 1e-9));
    mode.hover(Some([2.0, 8.0]), REACH, None);
    assert!(matches!(*mode.editing().unwrap().0, Constraint::AxisDistance { vertical: false, value, .. } if (value - 2.0).abs() < 1e-9));
    mode.hover(Some([2.2, 2.6]), REACH, None);
    assert!(matches!(mode.editing().unwrap().0, Constraint::Length { .. }));
    assert_eq!(doc.history().count(), steps, "nothing is in the document while it is placed");

    // Esc drops it; placed beside, 5 makes the roof 5 high.
    mode.back();
    assert!(mode.editing().is_none() && mode.shown().constraints().all(|(_, c)| c.value().is_none()));
    mode.hover(Some([2.0, 2.5]), REACH, None);
    mode.click(false, Instant::now());
    mode.dimensioned().unwrap().unwrap();
    mode.hover(Some([6.0, 2.5]), REACH, None);
    let sketch = mode.finish_editing(Some(5.0)).unwrap().unwrap();
    let command = mode.command(&mut doc, sketch);
    assert!(doc.commit(command));
    assert!(mode.refresh(&doc));
    let sketch = sketch_of(&doc, &mode);
    let (_, &Entity::Line { start, end }) = sketch.entities().find(|(_, e)| matches!(e, Entity::Line { .. })).unwrap() else { panic!() };
    let [a, b] = [start, end].map(|p| sketch.point(p).unwrap());
    assert!(((b[1] - a[1]).abs() - 5.0).abs() < 1e-9, "{a:?} {b:?}");
    let label = sketch.constraints().find(|(_, c)| c.value().is_some()).and_then(|(id, _)| sketch.label(id)).unwrap();
    assert!((label[0] - 6.0).abs() < 1e-9, "the label stays where it was placed: {label:?}");
}

/// Draws a line from `a` to `b` and ends the chain.
fn draw_line(doc: &mut Document, mode: &mut SketchMode, a: [f64; 2], b: [f64; 2]) {
    mode.set_tool(Some(Tool::Draw(SketchTool::Line)));
    click(doc, mode, a);
    click(doc, mode, b);
    mode.set_tool(None);
}

/// Drags the point at `from` to `to` and commits the release as the app does.
fn drag(doc: &mut Document, mode: &mut SketchMode, from: [f64; 2], to: [f64; 2]) -> Option<Refused> {
    mode.hover(Some(from), REACH, None);
    assert!(mode.start_drag());
    let moved = mode.drag_to(to).unwrap();
    let (sketch, refused) = mode.dropped(moved);
    let command = mode.command(doc, sketch);
    assert!(doc.commit(command));
    mode.end_drag(doc);
    refused
}

#[test]
fn a_point_dragged_onto_another_snaps_and_joins_it() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    draw_line(&mut doc, &mut mode, [1.0, 1.0], [4.0, 1.0]);
    draw_line(&mut doc, &mut mode, [6.0, 3.0], [8.0, 5.0]);
    let steps = doc.history().count();
    mode.hover(Some([6.0, 3.0]), REACH, None);
    assert!(mode.start_drag());
    mode.drag_to([4.1, 1.1]).unwrap();
    assert_eq!(mode.edited().cursor, Some(([4.0, 1.0], true)), "the snap shows while dragging");
    let moved = mode.drag_to([4.1, 1.1]).unwrap();
    let (sketch, refused) = mode.dropped(moved);
    assert!(refused.is_none());
    let command = mode.command(&mut doc, sketch);
    assert!(doc.commit(command));
    mode.end_drag(&doc);
    assert_eq!(doc.history().count(), steps + 1, "one step");
    let sketch = sketch_of(&doc, &mode);
    let points = sketch.entities().filter(|(_, e)| matches!(e, Entity::Point { .. })).count();
    assert_eq!(points, 4, "the origin and three ends");
    assert!(sketch.entities().any(|(_, e)| *e == Entity::Point { at: [4.0, 1.0] }));
}

#[test]
fn a_dragged_point_does_not_snap_to_its_own_lines_end() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    draw_line(&mut doc, &mut mode, [1.0, 1.0], [4.0, 3.0]);
    assert_eq!(drag(&mut doc, &mut mode, [4.0, 3.0], [1.1, 1.1]), None);
    let sketch = sketch_of(&doc, &mode);
    assert!(sketch.entities().any(|(_, e)| *e == Entity::Point { at: [1.1, 1.1] }));
}

#[test]
fn a_point_dragged_onto_a_lines_middle_stays_there() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    draw_line(&mut doc, &mut mode, [0.0, 0.0], [4.0, 0.0]);
    draw_line(&mut doc, &mut mode, [3.0, 3.0], [5.0, 5.0]);
    assert_eq!(drag(&mut doc, &mut mode, [3.0, 3.0], [2.05, 0.05]), None);
    let sketch = sketch_of(&doc, &mode);
    assert!(sketch.constraints().any(|(_, c)| matches!(c, Constraint::Midpoint(..))));
}

/// Two lines drawn as one chain from (0, 0) over (4, 0) to (4, 3), and
/// the second one selected.
fn corner(doc: &mut Document, mode: &mut SketchMode) -> EntityId {
    mode.set_tool(Some(Tool::Draw(SketchTool::Line)));
    for at in [[0.0, 0.0], [4.0, 0.0], [4.0, 3.0]] {
        click(doc, mode, at);
    }
    mode.set_tool(None);
    mode.hover(Some([4.0, 1.5]), REACH, None);
    mode.click(false, Instant::now());
    let Some(Item::Entity(line)) = mode.selected.last().cloned() else { panic!("no line selected") };
    line
}

#[test]
fn v_detaches_the_selected_line_and_a_click_places_its_end() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    let line = corner(&mut doc, &mut mode);
    let steps = doc.history().count();
    mode.hover(Some([4.2, 0.3]), REACH, None);
    assert!(mode.can_detach());
    mode.start_detach().unwrap();
    assert!(mode.hanging());
    let moved = mode.drag_to([6.0, -1.0]).unwrap();
    let (sketch, refused) = mode.dropped(moved);
    assert!(refused.is_none());
    let command = mode.command(&mut doc, sketch);
    assert!(doc.commit(command));
    mode.end_drag(&doc);
    assert_eq!(doc.history().count(), steps + 1, "one step");
    let sketch = sketch_of(&doc, &mode);
    let Some(&Entity::Line { start, .. }) = sketch.entity(line) else { panic!("the line is gone") };
    assert_eq!(sketch.point(start), Some([6.0, -1.0]));
    assert!(sketch.entities().any(|(_, e)| *e == Entity::Point { at: [4.0, 0.0] }), "the first line keeps its end");
}

#[test]
fn a_detached_end_is_put_back_by_esc_and_refused_where_nothing_is_joined() {
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    corner(&mut doc, &mut mode);
    let before = sketch_of(&doc, &mode);
    mode.start_detach().unwrap();
    let moved = mode.drag_to([6.0, -1.0]).unwrap();
    let command = mode.command(&mut doc, moved);
    doc.preview(command);
    assert!(doc.cancel());
    mode.end_drag(&doc);
    assert!(!mode.hanging());
    assert_eq!(sketch_of(&doc, &mode), before);
    // A line alone shares no end.
    let mut doc = Document::default();
    let mut mode = new_sketch(&doc);
    draw_line(&mut doc, &mut mode, [1.0, 1.0], [4.0, 1.0]);
    mode.hover(Some([2.5, 1.0]), REACH, None);
    mode.click(false, Instant::now());
    assert!(!mode.can_detach());
    assert!(mode.start_detach().is_err());
}

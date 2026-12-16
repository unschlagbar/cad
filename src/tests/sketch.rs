use std::f64::consts::FRAC_PI_6;

use super::region::area;
use crate::sketch::{Anchor, Constraint, ConstraintId, ConstraintKind, Entity, EntityId, Picked, Refused, Sketch};

fn close(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-7 && (a[1] - b[1]).abs() < 1e-7
}

fn line(sketch: &mut Sketch, a: [f64; 2], b: [f64; 2]) -> (EntityId, EntityId, EntityId) {
    let (p, q) = (sketch.add_point(a), sketch.add_point(b));
    (sketch.add_line(p, q).unwrap(), p, q)
}

/// The corners and sides of a rectangle with horizontal and vertical sides,
/// counter-clockwise from the bottom left.
struct Rectangle {
    corners: [EntityId; 4],
    sides: [EntityId; 4],
}

fn rectangle(sketch: &mut Sketch, at: [f64; 2], size: [f64; 2]) -> Rectangle {
    let [x, y] = at;
    let corners = [[x, y], [x + size[0], y], [x + size[0], y + size[1]], [x, y + size[1]]].map(|p| sketch.add_point(p));
    let sides = [0, 1, 2, 3].map(|k| sketch.add_line(corners[k], corners[(k + 1) % 4]).unwrap());
    for k in [0, 2] {
        sketch.constrain(Constraint::Horizontal(sides[k])).unwrap();
        sketch.constrain(Constraint::Vertical(sides[k + 1])).unwrap();
    }
    Rectangle { corners, sides }
}

fn line_length(sketch: &Sketch, id: EntityId) -> f64 {
    let Some(&Entity::Line { start, end }) = sketch.entity(id) else { panic!() };
    let (a, b) = (sketch.point(start).unwrap(), sketch.point(end).unwrap());
    (b[0] - a[0]).hypot(b[1] - a[1])
}

#[test]
fn a_dimensioned_rectangle_on_the_origin_is_fully_defined() {
    let mut sketch = Sketch::new();
    let r = rectangle(&mut sketch, [1.0, 2.0], [7.0, 3.0]);
    assert_eq!(sketch.freedom().free, 4);
    sketch.constrain(Constraint::Coincident(r.corners[0], Sketch::ORIGIN)).unwrap();
    sketch.constrain(Constraint::Length { line: r.sides[0], value: 20.0 }).unwrap();
    let height = sketch.constrain(Constraint::Length { line: r.sides[1], value: 10.0 }).unwrap();
    let freedom = sketch.freedom();
    assert_eq!(freedom.free, 0);
    assert!(freedom.moving.is_empty());
    assert!(close(sketch.point(r.corners[2]).unwrap(), [20.0, 10.0]));
    sketch.set_value(height, 12.5).unwrap();
    assert!(close(sketch.point(r.corners[2]).unwrap(), [20.0, 12.5]));
    assert_eq!(sketch.set_value(height, -1.0), Err(Refused::Invalid));
}

#[test]
fn a_contradicting_dimension_is_refused_and_names_what_it_contradicts() {
    let mut sketch = Sketch::new();
    let r = rectangle(&mut sketch, [0.0, 0.0], [5.0, 5.0]);
    sketch.constrain(Constraint::Coincident(r.corners[0], Sketch::ORIGIN)).unwrap();
    let bottom = sketch.constrain(Constraint::Length { line: r.sides[0], value: 20.0 }).unwrap();
    let before: Vec<_> = sketch.entities().map(|(id, e)| (id, e.clone())).collect();
    let refused = sketch.constrain(Constraint::Length { line: r.sides[2], value: 30.0 });
    let Err(Refused::Conflicting(on)) = refused else { panic!("{refused:?}") };
    assert!(on.contains(&bottom));
    let after: Vec<_> = sketch.entities().map(|(id, e)| (id, e.clone())).collect();
    assert_eq!(before, after);
    // The same length again follows from what is there.
    let refused = sketch.constrain(Constraint::Length { line: r.sides[2], value: 20.0 });
    assert!(matches!(refused, Err(Refused::Redundant(ref on)) if on.contains(&bottom)), "{refused:?}");
    let refused = sketch.constrain(Constraint::Parallel(r.sides[0], r.sides[2]));
    assert!(matches!(refused, Err(Refused::Redundant(_))), "{refused:?}");
}

#[test]
fn a_constraint_replaces_the_weaker_ones_it_implies() {
    let mut sketch = Sketch::new();
    let (top, _, _) = line(&mut sketch, [-2.0, 5.0], [5.0, 5.0]);
    sketch.constrain(Constraint::Horizontal(top)).unwrap();
    let on = sketch.add_point([0.0, 5.0]);
    let weaker = sketch.constrain(Constraint::PointOnLine(on, top)).unwrap();
    let midpoint = sketch.constrain(Constraint::Midpoint(on, top)).unwrap();
    assert!(sketch.constraint(weaker).is_none());
    assert!(sketch.constraint(midpoint).is_some());
    let Some(&Entity::Line { start, end }) = sketch.entity(top) else { panic!() };
    let (a, b) = (sketch.point(start).unwrap(), sketch.point(end).unwrap());
    assert!(close(sketch.point(on).unwrap(), [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]));
    // The weaker one follows from the stronger one and is refused.
    let refused = sketch.constrain(Constraint::PointOnLine(on, top));
    assert!(matches!(refused, Err(Refused::Redundant(ref by)) if by.contains(&midpoint)), "{refused:?}");
    // An equal one replaces nothing.
    let refused = sketch.constrain(Constraint::Horizontal(top));
    assert!(matches!(refused, Err(Refused::Redundant(_))), "{refused:?}");
}

#[test]
fn constraints_on_lines_hold() {
    let mut sketch = Sketch::new();
    let (a, a0, _) = line(&mut sketch, [0.0, 0.0], [10.0, 1.0]);
    let (b, b0, b1) = line(&mut sketch, [3.0, 4.0], [5.0, 9.0]);
    sketch.constrain(Constraint::Coincident(a0, Sketch::ORIGIN)).unwrap();
    sketch.constrain(Constraint::Horizontal(a)).unwrap();
    sketch.constrain(Constraint::Angle { a, b, value: FRAC_PI_6 }).unwrap();
    sketch.constrain(Constraint::Length { line: b, value: 4.0 }).unwrap();
    sketch.constrain(Constraint::Midpoint(b0, a)).unwrap();
    let (p, q) = (sketch.point(b0).unwrap(), sketch.point(b1).unwrap());
    let angle = (q[1] - p[1]).atan2(q[0] - p[0]);
    assert!((angle - FRAC_PI_6).abs() < 1e-9);
    assert!((line_length(&sketch, b) - 4.0).abs() < 1e-9);
    let Some(&Entity::Line { end: a1, .. }) = sketch.entity(a) else { panic!() };
    assert!((p[0] - sketch.point(a1).unwrap()[0] / 2.0).abs() < 1e-9 && p[1].abs() < 1e-9);

    let (c, _, _) = line(&mut sketch, [20.0, 0.0], [21.0, 8.0]);
    sketch.constrain(Constraint::Perpendicular(a, c)).unwrap();
    sketch.constrain(Constraint::Equal(a, c)).unwrap();
    assert!((line_length(&sketch, c) - line_length(&sketch, a)).abs() < 1e-9);
    let Some(&Entity::Line { start, end }) = sketch.entity(c) else { panic!() };
    assert!((sketch.point(start).unwrap()[0] - sketch.point(end).unwrap()[0]).abs() < 1e-9);

    let on = sketch.add_point([7.0, 2.0]);
    sketch.constrain(Constraint::PointOnLine(on, c)).unwrap();
    let off = sketch.add_point([3.0, 6.0]);
    let away = sketch.constrain(Constraint::LineDistance { point: off, line: a, value: 2.5 }).unwrap();
    assert_eq!(sketch.constraint(away).and_then(Constraint::value), Some(2.5));
    assert!((sketch.point(off).unwrap()[1] - 2.5).abs() < 1e-9);
    let Some(&Entity::Line { start, .. }) = sketch.entity(c) else { panic!() };
    assert!((sketch.point(on).unwrap()[0] - sketch.point(start).unwrap()[0]).abs() < 1e-9);

    let (s, t) = (sketch.add_point([4.0, 3.0]), sketch.add_point([6.0, -2.0]));
    sketch.constrain(Constraint::Symmetric { a: s, b: t, axis: a }).unwrap();
    let (s, t) = (sketch.point(s).unwrap(), sketch.point(t).unwrap());
    assert!((s[0] - t[0]).abs() < 1e-9 && (s[1] + t[1]).abs() < 1e-9);
}

#[test]
fn constraints_on_curves_hold() {
    let mut sketch = Sketch::new();
    let center = sketch.add_point([1.0, 1.0]);
    let circle = sketch.add_circle(center, 3.0).unwrap();
    sketch.constrain(Constraint::Coincident(center, Sketch::ORIGIN)).unwrap();
    sketch.constrain(Constraint::Diameter { curve: circle, value: 10.0 }).unwrap();
    assert!((sketch.radius(circle).unwrap() - 5.0).abs() < 1e-9);

    let (tangent, _, _) = line(&mut sketch, [-10.0, 7.0], [10.0, 6.0]);
    sketch.constrain(Constraint::Horizontal(tangent)).unwrap();
    sketch.constrain(Constraint::Tangent { a: tangent, b: circle, inside: false }).unwrap();
    let Some(&Entity::Line { start, .. }) = sketch.entity(tangent) else { panic!() };
    assert!((sketch.point(start).unwrap()[1] - 5.0).abs() < 1e-9);

    let (c, s, e) = (sketch.add_point([12.0, 0.0]), sketch.add_point([14.0, 0.0]), sketch.add_point([12.0, 5.0]));
    let arc = sketch.add_arc(c, s, e).unwrap();
    assert!(close(sketch.point(e).unwrap(), [12.0, 2.0]));
    sketch.constrain(Constraint::Tangent { a: arc, b: circle, inside: false }).unwrap();
    let (c, start) = (sketch.point(c).unwrap(), sketch.point(s).unwrap());
    let r = (start[0] - c[0]).hypot(start[1] - c[1]);
    assert!((c[0].hypot(c[1]) - (5.0 + r)).abs() < 1e-9);

    let inner_center = sketch.add_point([0.5, 0.2]);
    let inner = sketch.add_circle(inner_center, 1.0).unwrap();
    sketch.constrain(Constraint::Concentric(inner, circle)).unwrap();
    sketch.constrain(Constraint::Equal(inner, arc)).unwrap();
    assert!(close(sketch.point(inner_center).unwrap(), [0.0, 0.0]));
    assert!((sketch.radius(inner).unwrap() - sketch.radius(arc).unwrap()).abs() < 1e-9);

    let on = sketch.add_point([3.0, -9.0]);
    sketch.constrain(Constraint::PointOnCurve(on, circle)).unwrap();
    let p = sketch.point(on).unwrap();
    assert!((p[0].hypot(p[1]) - 5.0).abs() < 1e-9);
}

#[test]
fn an_arc_keeps_its_end_on_its_circle_while_dragged() {
    let mut sketch = Sketch::new();
    let (c, s, e) = (sketch.add_point([0.0, 0.0]), sketch.add_point([3.0, 0.0]), sketch.add_point([0.0, 3.0]));
    sketch.add_arc(c, s, e).unwrap();
    assert!(sketch.drag(s, [5.0, 0.0]));
    assert!(close(sketch.point(s).unwrap(), [5.0, 0.0]));
    let [center, start, end] = [c, s, e].map(|p| sketch.point(p).unwrap());
    let from_center = |p: [f64; 2]| (p[0] - center[0]).hypot(p[1] - center[1]);
    assert!((from_center(end) - from_center(start)).abs() < 1e-9);
}

#[test]
fn a_drag_moves_the_rest_as_little_as_it_can() {
    let mut sketch = Sketch::new();
    let (l, a, b) = line(&mut sketch, [0.0, 0.0], [10.0, 0.0]);
    sketch.constrain(Constraint::Length { line: l, value: 10.0 }).unwrap();
    assert!(sketch.drag(b, [20.0, 0.0]));
    assert!(close(sketch.point(b).unwrap(), [20.0, 0.0]));
    assert!(close(sketch.point(a).unwrap(), [10.0, 0.0]));
    // A fully defined point does not move; the origin never does.
    sketch.constrain(Constraint::Coincident(a, Sketch::ORIGIN)).unwrap();
    sketch.constrain(Constraint::Horizontal(l)).unwrap();
    let held = sketch.point(b).unwrap();
    assert!(!sketch.drag(b, [3.0, 3.0]) || close(sketch.point(b).unwrap(), held));
    assert!(!sketch.drag(Sketch::ORIGIN, [1.0, 1.0]));
}

#[test]
fn removing_a_line_takes_its_constraints_and_its_own_points() {
    let mut sketch = Sketch::new();
    let (first, a, shared) = line(&mut sketch, [0.0, 0.0], [5.0, 0.0]);
    let end = sketch.add_point([5.0, 5.0]);
    let second = sketch.add_line(shared, end).unwrap();
    let horizontal = sketch.constrain(Constraint::Horizontal(first)).unwrap();
    let vertical = sketch.constrain(Constraint::Vertical(second)).unwrap();
    sketch.remove(&[first]);
    assert!(sketch.entity(first).is_none() && sketch.entity(a).is_none());
    assert!(sketch.entity(shared).is_some() && sketch.entity(second).is_some());
    assert!(sketch.constraint(horizontal).is_none());
    assert!(sketch.constraint(vertical).is_some());
    sketch.remove(&[Sketch::ORIGIN]);
    assert!(sketch.point(Sketch::ORIGIN).is_some());
}

#[test]
fn constraints_of_the_wrong_kind_are_refused() {
    let mut sketch = Sketch::new();
    let (l, a, _) = line(&mut sketch, [0.0, 0.0], [1.0, 0.0]);
    assert_eq!(sketch.constrain(Constraint::Horizontal(a)), Err(Refused::Invalid));
    assert_eq!(sketch.constrain(Constraint::Parallel(l, l)), Err(Refused::Invalid));
    assert_eq!(sketch.constrain(Constraint::Radius { curve: l, value: 1.0 }), Err(Refused::Invalid));
    assert_eq!(sketch.constrain(Constraint::Length { line: l, value: 0.0 }), Err(Refused::Invalid));
    assert_eq!(sketch.set_value(ConstraintId(99), 1.0), Err(Refused::Invalid));
}

/// 50 rectangles side by side, 400 constraints and 400 unknowns, dragged
/// at one end: the time per drag.
#[test]
fn a_large_sketch_solves_a_drag_quickly() {
    let mut sketch = Sketch::new();
    let rectangles: Vec<Rectangle> = (0..50).map(|k| rectangle(&mut sketch, [k as f64 * 12.0, 0.0], [10.0, 5.0])).collect();
    for pair in rectangles.windows(2) {
        sketch.constrain(Constraint::Distance { a: pair[0].corners[1], b: pair[1].corners[0], value: 2.0 }).unwrap();
        let gap = sketch.add_line(pair[0].corners[1], pair[1].corners[0]).unwrap();
        sketch.constrain(Constraint::Horizontal(gap)).unwrap();
    }
    for r in &rectangles {
        sketch.constrain(Constraint::Length { line: r.sides[0], value: 10.0 }).unwrap();
    }
    let constraints = sketch.constraints().count();
    let corner = rectangles[49].corners[2];
    let start = std::time::Instant::now();
    let drags = 20;
    for k in 0..drags {
        let at = sketch.point(corner).unwrap();
        assert!(sketch.drag(corner, [at[0] + 0.1, at[1] + 0.05 * k as f64]));
    }
    let each = start.elapsed().as_secs_f64() * 1000.0 / drags as f64;
    println!("{constraints} constraints: {each:.2} ms per drag");
    assert!(close(sketch.point(rectangles[0].corners[1]).unwrap(), {
        let c = sketch.point(rectangles[0].corners[0]).unwrap();
        [c[0] + 10.0, c[1]]
    }));
}

#[test]
fn profiles_follow_the_solved_curves() {
    let mut sketch = Sketch::new();
    let r = rectangle(&mut sketch, [0.0, 0.0], [10.0, 6.0]);
    let center = sketch.add_point([4.0, 3.0]);
    let hole = sketch.add_circle(center, 1.0).unwrap();
    // A lone arc touching nothing bounds nothing.
    let [c, s, e] = [[20.0, 0.0], [21.0, 0.0], [20.0, 1.0]].map(|p| sketch.add_point(p));
    sketch.add_arc(c, s, e).unwrap();
    let length = sketch.constrain(Constraint::Length { line: r.sides[0], value: 10.0 }).unwrap();
    let profiles = sketch.profiles();
    assert_eq!(profiles.len(), 2);
    let plate = profiles.iter().find(|p| p.holes.len() == 1).unwrap();
    let mut tags: Vec<u32> = r.sides.iter().map(|s| s.0).collect();
    tags.push(hole.0);
    let mut names: Vec<(u32, bool)> = tags.iter().map(|&t| (t, true)).collect();
    // The hole runs its circle clockwise.
    names.last_mut().unwrap().1 = false;
    assert_eq!(plate.name(), names);
    assert!((area(&plate) - (60.0 - std::f64::consts::PI)).abs() < 1e-9);
    sketch.set_value(length, 20.0).unwrap();
    let grown = sketch.profiles().into_iter().find(|p| p.holes.len() == 1).unwrap();
    assert!((area(&grown) - (120.0 - std::f64::consts::PI)).abs() < 1e-6);
}

#[test]
fn an_arc_closes_a_profile() {
    let mut sketch = Sketch::new();
    // A D shape: a line from (0, -2) to (0, 2) and the arc around the origin back.
    let (_, top, bottom) = line(&mut sketch, [0.0, 2.0], [0.0, -2.0]);
    sketch.add_arc(Sketch::ORIGIN, bottom, top).unwrap();
    let profiles = sketch.profiles();
    assert_eq!(profiles.len(), 1);
    assert!((area(&profiles[0]) - 2.0 * std::f64::consts::PI).abs() < 1e-9);
}

fn has(sketch: &Sketch, constraint: &Constraint) -> bool {
    sketch.constraints().any(|(_, c)| c == constraint)
}

#[test]
fn a_nearly_level_line_is_drawn_level() {
    let mut sketch = Sketch::new();
    let (line, end) = sketch.draw_line(Anchor::Free([1.0, 1.0]), Anchor::Free([5.0, 1.1])).unwrap();
    assert!(has(&sketch, &Constraint::Horizontal(line)));
    let Some(Entity::Line { start, .. }) = sketch.entity(line).cloned() else { panic!() };
    assert!((sketch.point(start).unwrap()[1] - sketch.point(end).unwrap()[1]).abs() < 1e-9);
    let (upright, _) = sketch.draw_line(Anchor::Point(end), Anchor::Free([5.1, 4.0])).unwrap();
    assert!(has(&sketch, &Constraint::Vertical(upright)));
    let (slanted, _) = sketch.draw_line(Anchor::Free([0.0, 0.0]), Anchor::Free([3.0, 2.0])).unwrap();
    assert!(!sketch.constraints().any(|(_, c)| c.entities() == [slanted]));
}

#[test]
fn a_point_drawn_near_another_snaps_onto_it() {
    let mut sketch = Sketch::new();
    let (line, end) = sketch.draw_line(Anchor::Free([1.0, 2.0]), Anchor::Free([4.0, 5.0])).unwrap();
    assert_eq!(sketch.anchor([4.05, 4.98], 0.1, &[]), Anchor::Point(end));
    // Near the line but no point: on the line, where it is nearest.
    let Anchor::On { curve, at } = sketch.anchor([1.6, 2.4], 0.2, &[]) else { panic!() };
    assert_eq!(curve, line);
    assert!((at[0] - 1.5).abs() < 1e-9 && (at[1] - 2.5).abs() < 1e-9);
    // Near its middle: the middle, as a point would be.
    assert_eq!(sketch.anchor([2.6, 3.4], 0.2, &[]), Anchor::Middle(line));
    assert_eq!(sketch.anchor_at(Anchor::Middle(line)), Some([2.5, 3.5]));
    assert_eq!(sketch.anchor([9.0, 9.0], 0.2, &[]), Anchor::Free([9.0, 9.0]));
    assert_eq!(sketch.anchor([0.01, 0.0], 0.1, &[]), Anchor::Point(Sketch::ORIGIN));
}

#[test]
fn a_point_drawn_on_a_curve_stays_on_it() {
    let mut sketch = Sketch::new();
    let circle = sketch.draw_circle(Anchor::Point(Sketch::ORIGIN), 2.0).unwrap();
    let on = sketch.anchor([2.1, 0.1], 0.3, &[]);
    let (_, end) = sketch.draw_line(on, Anchor::Free([5.0, 3.0])).unwrap();
    let Some(Entity::Line { start, .. }) = sketch.entities().find(|(_, e)| matches!(e, Entity::Line { .. })).map(|(_, e)| e.clone())
    else {
        panic!()
    };
    assert!(has(&sketch, &Constraint::PointOnCurve(start, circle)));
    assert!(sketch.drag(end, [5.0, -3.0]));
    let p = sketch.point(start).unwrap();
    assert!((p[0].hypot(p[1]) - 2.0).abs() < 1e-9);
}

#[test]
fn a_rectangle_is_four_level_and_upright_sides_around_one_region() {
    let mut sketch = Sketch::new();
    let sides = sketch.draw_rectangle(Anchor::Point(Sketch::ORIGIN), Anchor::Free([4.0, 3.0])).unwrap();
    assert!(has(&sketch, &Constraint::Horizontal(sides[0])));
    assert!(has(&sketch, &Constraint::Vertical(sides[1])));
    assert!(has(&sketch, &Constraint::Horizontal(sides[2])));
    assert!(has(&sketch, &Constraint::Vertical(sides[3])));
    let profiles = sketch.profiles();
    assert_eq!(profiles.len(), 1);
    assert!((area(&profiles[0]) - 12.0).abs() < 1e-9);
    // Two free parameters left: the far corner.
    assert_eq!(sketch.freedom().free, 2);
    let before = sketch.clone();
    assert_eq!(sketch.draw_rectangle(Anchor::Free([1.0, 1.0]), Anchor::Free([1.0, 5.0])), None);
    assert_eq!(sketch, before);
}

#[test]
fn an_arc_ends_in_the_direction_drawn() {
    let mut sketch = Sketch::new();
    let (_, end) = sketch.draw_line(Anchor::Free([0.0, 3.0]), Anchor::Free([0.0, 6.0])).unwrap();
    let arc = sketch.draw_arc(Anchor::Point(Sketch::ORIGIN), Anchor::Free([2.0, 0.0]), Anchor::Free([0.0, 5.0])).unwrap();
    let Some(&Entity::Arc { end: arc_end, .. }) = sketch.entity(arc) else { panic!() };
    assert_eq!(sketch.point(arc_end), Some([0.0, 2.0]));
    // Ending on a point joins it, which the solver then holds on the circle.
    let joined = sketch.draw_arc(Anchor::Point(Sketch::ORIGIN), Anchor::Free([-3.0, 0.0]), Anchor::Point(end)).unwrap();
    let Some(&Entity::Arc { start: s, end: e, .. }) = sketch.entity(joined) else { panic!() };
    assert!([s, e].iter().any(|&p| has(&sketch, &Constraint::Coincident(p, end))));
    let p = sketch.point(end).unwrap();
    assert!((p[0].hypot(p[1]) - sketch.radius(joined).unwrap()).abs() < 1e-9);
}

#[test]
fn an_arc_takes_the_shorter_way_round() {
    let mut sketch = Sketch::new();
    // From +X toward -Y: a quarter turn clockwise, not three counter-clockwise.
    let arc = sketch.draw_arc(Anchor::Point(Sketch::ORIGIN), Anchor::Free([2.0, 0.0]), Anchor::Free([0.0, -5.0])).unwrap();
    let Some(&Entity::Arc { start, end, .. }) = sketch.entity(arc) else { panic!() };
    assert_eq!(sketch.point(start), Some([0.0, -2.0]));
    assert_eq!(sketch.point(end), Some([2.0, 0.0]));
}

#[test]
fn a_selection_is_offered_the_constraints_that_fit_and_hold() {
    let mut sketch = Sketch::new();
    let (level, end) = sketch.draw_line(Anchor::Free([0.0, 1.0]), Anchor::Free([4.0, 1.0])).unwrap();
    let (slanted, _) = sketch.draw_line(Anchor::Free([0.0, 3.0]), Anchor::Free([3.0, 5.0])).unwrap();
    // Already level: only upright is left, and that contradicts it.
    assert_eq!(sketch.offered(&[level]), []);
    assert_eq!(sketch.offered(&[slanted]), [Constraint::Horizontal(slanted), Constraint::Vertical(slanted)]);
    let offered = sketch.offered(&[slanted, level]);
    assert!(offered.contains(&Constraint::Parallel(level, slanted)) || offered.contains(&Constraint::Parallel(slanted, level)));
    assert_eq!(offered.len(), 3);
    let circle = sketch.draw_circle(Anchor::Free([8.0, 8.0]), 1.0).unwrap();
    assert_eq!(sketch.offered(&[circle, end]), [Constraint::PointOnCurve(end, circle)]);
    assert_eq!(sketch.offered(&[circle, slanted, level]), []);
}

#[test]
fn a_dimension_measures_the_selection_as_it_is() {
    let mut sketch = Sketch::new();
    let (line, end) = sketch.draw_line(Anchor::Free([0.0, 0.5]), Anchor::Free([3.0, 4.5])).unwrap();
    assert_eq!(sketch.dimension(&[line]), Some(Constraint::Length { line, value: 5.0 }));
    let Some(Constraint::Distance { value, .. }) = sketch.dimension(&[Sketch::ORIGIN, end]) else { panic!() };
    assert!((value - 4.5_f64.hypot(3.0)).abs() < 1e-12);
    let circle = sketch.draw_circle(Anchor::Free([8.0, 8.0]), 1.5).unwrap();
    assert_eq!(sketch.dimension(&[circle]), Some(Constraint::Diameter { curve: circle, value: 3.0 }));
    let (upright, _) = sketch.draw_line(Anchor::Free([6.0, 0.0]), Anchor::Free([6.0, 2.0])).unwrap();
    let (level, _) = sketch.draw_line(Anchor::Free([7.0, 0.0]), Anchor::Free([9.0, 0.0])).unwrap();
    let Some(Constraint::Angle { a, b, value }) = sketch.dimension(&[upright, level]) else { panic!() };
    let quarter = std::f64::consts::FRAC_PI_2;
    assert!((a, b) == (upright, level) && (value - 3.0 * quarter).abs() < 1e-12);
    // Taken as measured, it holds without moving anything.
    let before = sketch.clone();
    sketch.constrain(sketch.dimension(&[line]).unwrap()).unwrap();
    assert_eq!(sketch.point(end), before.point(end));
    assert_eq!(sketch.dimension(&[circle, line, end]), None);
}

#[test]
fn a_label_follows_what_its_dimension_measures_and_goes_with_it() {
    let mut sketch = Sketch::new();
    let (line, p, q) = line(&mut sketch, [0.0, 0.0], [2.0, 0.0]);
    let length = sketch.constrain(Constraint::Length { line, value: 2.0 }).unwrap();
    assert_eq!(sketch.label(length), None);
    assert!(sketch.place_label(length, [1.5, 0.5]));
    let at = sketch.label(length).unwrap();
    assert!((at[0] - 1.5).abs() < 1e-12 && (at[1] - 0.5).abs() < 1e-12, "{at:?}");
    // The line turned a quarter and moved: the label turns and moves with it.
    let mut moved = sketch.clone();
    assert!(moved.drag(q, [0.0, 2.0]));
    let [a, b] = [p, q].map(|id| moved.point(id).unwrap());
    let middle = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let along = [(b[0] - a[0]) / 2.0, (b[1] - a[1]) / 2.0];
    let at = moved.label(length).unwrap();
    let expected = [middle[0] + along[0] * 0.5 - along[1] * 0.5, middle[1] + along[1] * 0.5 + along[0] * 0.5];
    assert!((at[0] - expected[0]).hypot(at[1] - expected[1]) < 1e-9, "{at:?} {expected:?}");
    // A geometric constraint has no label, and removing the dimension takes its label.
    let level = sketch.constrain(Constraint::Horizontal(line)).unwrap();
    assert!(!sketch.place_label(level, [0.0, 1.0]));
    sketch.unconstrain(&[length]);
    assert_eq!(sketch.placed_labels().count(), 0);
}

#[test]
fn references_never_move_and_go_when_nothing_uses_them() {
    use crate::sketch::Reference;
    let mut sketch = Sketch::new();
    let edge = sketch.add_reference(Reference::Line([3.0, 0.0], [3.0, 1.0]));
    let hole = sketch.add_reference(Reference::Circle { center: [0.0, 5.0], radius: 1.0 });
    let unused = sketch.add_reference(Reference::Point([9.0, 9.0]));
    let (line, p, q) = line(&mut sketch, [0.0, 0.0], [2.0, 0.5]);
    sketch.constrain(Constraint::PointOnLine(q, edge)).unwrap();
    sketch.constrain(Constraint::Horizontal(line)).unwrap();
    let (at, level) = (sketch.point(q).unwrap(), sketch.point(p).unwrap()[1]);
    assert!((at[0] - 3.0).abs() < 1e-9 && (at[1] - level).abs() < 1e-9, "{at:?}");
    assert_eq!(sketch.reference(edge), Some(Reference::Line([3.0, 0.0], [3.0, 1.0])));
    // A reference is fixed: its handles are not dragged nor snapped to.
    let Some(&Entity::Line { start, .. }) = sketch.entity(edge) else { panic!() };
    assert!(sketch.is_fixed(start) && sketch.is_handle(start));
    assert!(!sketch.drag(start, [4.0, 0.0]));
    assert_ne!(sketch.nearest([3.0, 0.02], 0.1, &[]), Some(start));
    // A curve on the hole's centre uses it; the lone point is pruned.
    let center = match *sketch.entity(hole).unwrap() {
        Entity::Circle { center, .. } => center,
        _ => panic!(),
    };
    sketch.add_circle(center, 2.0).unwrap();
    sketch.prune_references();
    assert!(sketch.is_reference(edge) && sketch.is_reference(hole));
    assert!(!sketch.is_reference(unused) && sketch.entity(unused).is_none());
    // Moved from outside, the sketch follows when solved.
    assert!(sketch.place_reference(edge, Reference::Line([4.0, 0.0], [4.0, 1.0])));
    assert!(sketch.solve());
    assert!((sketch.point(q).unwrap()[0] - 4.0).abs() < 1e-9);
    let p = sketch.point(p).unwrap();
    assert!(p[0].abs() < 1e-9 && (p[1] - level).abs() < 1e-9, "a free point stays where it is: {p:?}");
    assert!(!sketch.place_reference(edge, Reference::Point([0.0, 0.0])), "of its own kind");
}

#[test]
fn picks_make_a_constraint_in_any_order() {
    let mut sketch = Sketch::new();
    let (a, p, _) = line(&mut sketch, [0.0, 0.0], [4.0, 0.0]);
    let (b, q, _) = line(&mut sketch, [0.0, 3.0], [3.0, 5.0]);
    let circle = sketch.draw_circle(Anchor::Free([8.0, 8.0]), 1.0).unwrap();
    let pick = |kind, picked: &[EntityId]| sketch.pick(kind, picked);
    assert_eq!(pick(ConstraintKind::Horizontal, &[a]), Picked::Complete(Constraint::Horizontal(a)));
    assert_eq!(pick(ConstraintKind::Parallel, &[a]), Picked::Partial);
    assert!(matches!(pick(ConstraintKind::Parallel, &[b, a]), Picked::Complete(Constraint::Parallel(..))));
    assert_eq!(pick(ConstraintKind::Coincident, &[circle, p]), Picked::Complete(Constraint::PointOnCurve(p, circle)));
    assert_eq!(pick(ConstraintKind::Coincident, &[p, b]), Picked::Complete(Constraint::PointOnLine(p, b)));
    assert_eq!(pick(ConstraintKind::Symmetric, &[p, q]), Picked::Partial);
    assert!(matches!(pick(ConstraintKind::Symmetric, &[p, b, q]), Picked::Complete(Constraint::Symmetric { .. })));
    // A point is no part of a parallel, and nothing is picked twice.
    assert_eq!(pick(ConstraintKind::Parallel, &[a, p]), Picked::Wrong);
    assert_eq!(pick(ConstraintKind::Parallel, &[a, a]), Picked::Wrong);
    assert_eq!(pick(ConstraintKind::Horizontal, &[a, b]), Picked::Wrong);
}

#[test]
fn the_sketchs_own_line_on_a_model_edge_is_nearer_than_the_edge() {
    use crate::sketch::Reference;

    let mut sketch = Sketch::new();
    let edge = sketch.add_reference(Reference::Line([3.0, 0.0], [3.0, 10.0]));
    let corner = sketch.add_reference(Reference::Point([3.0, 0.0]));
    let (a, b) = (sketch.add_point([3.0, 2.0]), sketch.add_point([3.0, 8.0]));
    let line = sketch.add_line(a, b).unwrap();
    assert_eq!(sketch.nearest([3.0, 5.0], 0.5, &[]), Some(line), "on both, the sketch's line");
    assert_eq!(sketch.nearest([3.01, 2.0], 0.5, &[]), Some(a), "a point before any curve");
    assert_eq!(sketch.nearest([3.0, 9.0], 0.5, &[]), Some(edge), "past the line, the edge");
    assert_eq!(sketch.nearest([3.0, 0.1], 0.5, &[]), Some(corner));
}

#[test]
fn construction_curves_bound_no_region() {
    let mut sketch = Sketch::new();
    sketch.draw_rectangle(Anchor::Free([0.0, 0.0]), Anchor::Free([4.0, 2.0])).unwrap();
    let side = sketch.entities().find(|(_, e)| matches!(e, Entity::Line { .. })).unwrap().0;
    let (across, _) = sketch.draw_line(Anchor::Free([2.0, -1.0]), Anchor::Free([2.0, 3.0])).unwrap();
    assert_eq!(sketch.profiles().len(), 2);
    let point = sketch.entity(across).unwrap().points()[0];
    assert!(!sketch.toggle_construction(&[point]), "a point is no curve");

    assert!(sketch.toggle_construction(&[across, point]));
    assert!(sketch.is_construction(across) && !sketch.is_construction(point));
    assert_eq!(sketch.profiles().len(), 1, "the line no longer splits the rectangle");
    // Some construction: all become it; all of them: all back.
    assert!(sketch.toggle_construction(&[across, side]));
    assert_eq!(sketch.construction().collect::<Vec<_>>().len(), 2);
    assert!(sketch.profiles().is_empty());
    assert!(sketch.toggle_construction(&[across, side]));
    assert_eq!(sketch.construction().count(), 0);
    assert_eq!(sketch.profiles().len(), 2);

    sketch.toggle_construction(&[across]);
    sketch.remove(&[across]);
    assert_eq!(sketch.construction().count(), 0, "removed with its curve");
    let origin = vec![(Sketch::ORIGIN, Entity::Point { at: [0.0, 0.0] })];
    assert!(Sketch::restore(origin, vec![], vec![], vec![], vec![Sketch::ORIGIN], 1, 0).is_err(), "only curves are construction");
}

#[test]
fn an_axis_dimension_orders_its_points_and_holds_one_axis() {
    let mut sketch = Sketch::new();
    let (line, a, b) = line(&mut sketch, [3.0, 4.0], [1.0, 1.0]);
    assert_eq!(sketch.axis_dimension(&[line], false), Some(Constraint::AxisDistance { a: b, b: a, vertical: false, value: 2.0 }));
    let level = sketch.add_point([5.0, 4.0]);
    assert_eq!(sketch.axis_dimension(&[a, level], true), None, "level points have no height");
    let tall = sketch.axis_dimension(&[a, b], true).unwrap();
    let id = sketch.constrain(tall).unwrap();
    sketch.set_value(id, 5.0).unwrap();
    let [p, q] = [a, b].map(|id| sketch.point(id).unwrap());
    assert!((p[1] - q[1] - 5.0).abs() < 1e-9, "{p:?} {q:?}");
    assert_eq!(sketch.constraint(id).unwrap().name(), "Vertical distance");
}
#[test]
fn a_point_drawn_on_a_lines_middle_stays_there() {
    let mut sketch = Sketch::new();
    let (line, _) = sketch.draw_line(Anchor::Free([0.0, 0.0]), Anchor::Free([4.0, 2.0])).unwrap();
    let middle = sketch.anchor([2.05, 0.95], 0.2, &[]);
    assert_eq!(middle, Anchor::Middle(line));
    let (_, end) = sketch.draw_line(Anchor::Free([2.0, 5.0]), middle).unwrap();
    assert!(sketch.constraints().any(|(_, c)| *c == Constraint::Midpoint(end, line)));
    // A longer line keeps the point in its middle.
    let length = sketch.constrain(Constraint::Length { line, value: 10.0 }).unwrap();
    sketch.set_value(length, 12.0).unwrap();
    let (p, m) = (sketch.point(end).unwrap(), sketch.middle(line).unwrap());
    assert!((p[0] - m[0]).abs() < 1e-9 && (p[1] - m[1]).abs() < 1e-9, "{p:?} {m:?}");
    // A point nearer than the middle wins.
    let (_, near) = sketch.draw_line(Anchor::Free([8.0, 8.0]), Anchor::Free([m[0] + 0.1, m[1]])).unwrap();
    assert_eq!(sketch.anchor([m[0] + 0.08, m[1]], 0.2, &[]), Anchor::Point(near));
}
#[test]
fn the_bounds_hold_the_sketchs_own_geometry_only() {
    let mut sketch = Sketch::new();
    assert_eq!(sketch.bounds(), None, "the origin alone has none");
    line(&mut sketch, [1.0, 2.0], [3.0, 2.5]);
    assert_eq!(sketch.bounds(), Some([[1.0, 2.0], [3.0, 2.5]]));
    let center = sketch.add_point([5.0, 5.0]);
    sketch.add_circle(center, 1.0).unwrap();
    assert_eq!(sketch.bounds(), Some([[1.0, 2.0], [6.0, 6.0]]));
    // An arc over the top of its circle reaches down only to its ends.
    let [c, a, b] = [[10.0, 0.0], [11.0, 0.0], [9.0, 0.0]].map(|p| sketch.add_point(p));
    sketch.add_arc(c, a, b).unwrap();
    assert_eq!(sketch.bounds(), Some([[1.0, 0.0], [11.0, 6.0]]));
    sketch.add_reference(crate::sketch::Reference::Line([-50.0, -50.0], [-40.0, -50.0]));
    assert_eq!(sketch.bounds(), Some([[1.0, 0.0], [11.0, 6.0]]), "references are the model's");
}
#[test]
fn joined_points_become_one_and_their_constraints_follow() {
    let mut sketch = Sketch::new();
    let (first, a, b) = line(&mut sketch, [0.0, 0.0], [4.0, 0.0]);
    let (second, c, d) = line(&mut sketch, [4.1, 0.2], [6.0, 3.0]);
    let distance = sketch.constrain(Constraint::Distance { a: c, b: d, value: 3.0 }).unwrap();
    sketch.join(c, b).unwrap();
    assert!(sketch.entity(c).is_none());
    assert_eq!(sketch.entity(second), Some(&Entity::Line { start: b, end: d }));
    assert_eq!(sketch.constraint(distance), Some(&Constraint::Distance { a: b, b: d, value: 3.0 }));
    assert!((line_length(&sketch, second) - 3.0).abs() < 1e-7);
    // A line's own ends, and the far ends of two lines now sharing one, are refused.
    let before = sketch.clone();
    assert_eq!(sketch.join(a, b), Err(Refused::Invalid));
    let (_, e, f) = line(&mut sketch, [0.1, 0.1], [3.9, 0.1]);
    sketch.join(e, a).unwrap();
    assert_eq!(sketch.join(f, b), Err(Refused::Invalid), "the line would double {first:?}");
    assert!(sketch.entity(f).is_some());
    assert_eq!(sketch.entity(first), before.entity(first));
}

#[test]
fn a_point_attached_to_a_lines_middle_or_a_curve_is_held_there() {
    let mut sketch = Sketch::new();
    let (base, ..) = line(&mut sketch, [0.0, 0.0], [4.0, 0.0]);
    let (_, p, _) = line(&mut sketch, [2.1, 0.1], [2.0, 3.0]);
    sketch.attach(p, Anchor::Middle(base)).unwrap();
    assert!(has(&sketch, &Constraint::Midpoint(p, base)));
    let center = sketch.add_point([10.0, 0.0]);
    let circle = sketch.add_circle(center, 2.0).unwrap();
    let (_, q, _) = line(&mut sketch, [12.1, 0.0], [14.0, 3.0]);
    sketch.attach(q, Anchor::On { curve: circle, at: [12.0, 0.0] }).unwrap();
    assert!(has(&sketch, &Constraint::PointOnCurve(q, circle)));
    let (q, c, r) = (sketch.point(q).unwrap(), sketch.point(center).unwrap(), sketch.radius(circle).unwrap());
    assert!(((q[0] - c[0]).hypot(q[1] - c[1]) - r).abs() < 1e-7);
}

#[test]
fn a_detached_curve_gets_an_end_of_its_own_and_the_constraints_stay() {
    let mut sketch = Sketch::new();
    let (first, a, b) = line(&mut sketch, [0.0, 0.0], [4.0, 0.0]);
    let c = sketch.add_point([4.0, 3.0]);
    let second = sketch.add_line(b, c).unwrap();
    let distance = sketch.constrain(Constraint::Distance { a: Sketch::ORIGIN, b, value: 4.0 }).unwrap();
    assert_eq!(sketch.joined_ends(second, &[first]), vec![b]);
    assert_eq!(sketch.joined_ends(first, &[]), vec![b]);
    assert_eq!(sketch.detach(first, a), None, "an end joined to nothing");
    let end = sketch.detach(second, b).unwrap();
    assert_ne!(end, b);
    assert_eq!(sketch.entity(second), Some(&Entity::Line { start: end, end: c }));
    assert_eq!(sketch.entity(first), Some(&Entity::Line { start: a, end: b }));
    assert!(sketch.constraint(distance).is_some(), "it stays on the point the first line keeps");
    assert!(sketch.joined_ends(second, &[]).is_empty());
}

#[test]
fn an_end_joined_by_a_coincident_constraint_is_detached_by_dropping_it() {
    let mut sketch = Sketch::new();
    let (first, _, b) = line(&mut sketch, [0.0, 0.0], [4.0, 0.0]);
    let (second, c, _) = line(&mut sketch, [4.0, 0.0], [4.0, 3.0]);
    sketch.constrain(Constraint::Coincident(b, c)).unwrap();
    assert_eq!(sketch.joined_ends(second, &[first]), vec![c]);
    assert_eq!(sketch.detach(second, c), Some(c));
    assert!(sketch.constraints().all(|(_, c)| !matches!(c, Constraint::Coincident(..))));
}

/// The line of `sketch` whose points all have `x` (`vertical`) or `y` there.
fn line_at(sketch: &Sketch, vertical: bool, at: f64) -> EntityId {
    let axis = usize::from(!vertical);
    (sketch.entities())
        .find(|(_, e)| match **e {
            Entity::Line { start, end } => [start, end].iter().all(|&p| (sketch.point(p).unwrap()[axis] - at).abs() < 1e-9),
            _ => false,
        })
        .map(|(id, _)| id)
        .unwrap()
}

#[test]
fn a_rectangles_side_is_placed_by_the_dimension_with_an_end_on_it() {
    let mut sketch = Sketch::new();
    sketch.draw_rectangle(Anchor::Free([10.0, 0.0]), Anchor::Free([50.0, 30.0])).unwrap();
    let bottom = line_at(&sketch, false, 0.0);
    let Entity::Line { start, end } = *sketch.entity(bottom).unwrap() else { unreachable!() };
    let left_corner = if sketch.point(start).unwrap()[0] < 20.0 { start } else { end };
    let length = sketch.constrain(Constraint::Length { line: bottom, value: 40.0 }).unwrap();
    let offset = Constraint::AxisDistance { a: Sketch::ORIGIN, b: left_corner, vertical: false, value: 10.0 };
    let offset = sketch.constrain(offset).unwrap();

    let right = line_at(&sketch, true, 50.0);
    let placing = sketch.placing(right, [50.0, 15.0], [1.0, 0.0]).unwrap();
    assert_eq!((placing.constraint, placing.value), (length, 40.0), "the width, not the offset that moves it all");
    assert!((placing.per_value - 1.0).abs() < 1e-6);
    // Both have an end on the left side: the newer one places it.
    let left = line_at(&sketch, true, 10.0);
    let placing = sketch.placing(left, [10.0, 15.0], [-1.0, 0.0]).unwrap();
    assert_eq!(placing.constraint, offset);
    assert!((placing.per_value + 1.0).abs() < 1e-6, "a larger offset moves the left side in");
}

#[test]
fn a_circle_is_placed_by_its_diameter_at_half_the_rate_and_a_free_line_by_nothing() {
    let mut sketch = Sketch::new();
    let circle = sketch.add_circle(Sketch::ORIGIN, 5.0).unwrap();
    let diameter = sketch.constrain(Constraint::Diameter { curve: circle, value: 10.0 }).unwrap();
    let out = sketch.placing(circle, [5.0, 0.0], [1.0, 0.0]).unwrap();
    assert_eq!(out.constraint, diameter);
    assert!((out.per_value - 0.5).abs() < 1e-6);
    let into = sketch.placing(circle, [0.0, 5.0], [0.0, -1.0]).unwrap();
    assert!((into.per_value + 0.5).abs() < 1e-6, "a hole's wall faces its centre");

    let mut free = Sketch::new();
    let (line, _) = free.draw_line(Anchor::Free([0.0, 3.0]), Anchor::Free([9.0, 3.0])).unwrap();
    assert_eq!(free.placing(line, [4.0, 3.0], [0.0, 1.0]), None);
}

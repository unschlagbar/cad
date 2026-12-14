use std::f64::consts::{PI, TAU};

use crate::kernel::region::{Curve, Loop, Region, regions};

fn line(from: [f64; 2], to: [f64; 2]) -> Curve {
    Curve::Line { from, to }
}

fn rectangle(tag: u32, x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<(u32, Curve)> {
    vec![
        (tag, line([x0, y0], [x1, y0])),
        (tag + 1, line([x1, y0], [x1, y1])),
        (tag + 2, line([x1, y1], [x0, y1])),
        (tag + 3, line([x0, y1], [x0, y0])),
    ]
}

/// The tags of the curves around a region.
fn tags(region: &Region) -> Vec<u32> {
    let mut tags: Vec<u32> = region.name().iter().map(|&(tag, _)| tag).collect();
    tags.dedup();
    tags
}

/// Signed: holes count negative.
pub fn area(region: &Region) -> f64 {
    region.loops().map(Loop::area).sum()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * b.abs().max(1.0)
}

fn areas(regions: &[Region]) -> Vec<f64> {
    let mut areas: Vec<f64> = regions.iter().map(area).collect();
    areas.sort_by(f64::total_cmp);
    areas
}

fn assert_closed(region: &Region) {
    for l in region.loops() {
        for (i, piece) in l.pieces.iter().enumerate() {
            assert_eq!(piece.to, l.pieces[(i + 1) % l.pieces.len()].from);
        }
    }
    assert!(region.outer.area() > 0.0);
    assert!(region.holes.iter().all(|h| h.area() < 0.0));
}

#[test]
fn a_rectangle_is_one_region() {
    let found = regions(&rectangle(0, 0.0, 0.0, 4.0, 3.0));
    assert_eq!(found.len(), 1);
    assert_closed(&found[0]);
    assert!(close(area(&found[0]), 12.0));
    assert_eq!(found[0].name(), [0, 1, 2, 3].map(|t| (t, true)));
}

#[test]
fn open_ends_and_lone_lines_bound_nothing() {
    let mut curves = rectangle(0, 0.0, 0.0, 4.0, 3.0);
    curves.push((10, line([4.0, 3.0], [6.0, 5.0])));
    curves.push((11, line([10.0, 10.0], [12.0, 10.0])));
    curves.push((12, line([1.0, 1.0], [2.0, 2.0])));
    let found = regions(&curves);
    assert_eq!(found.len(), 1);
    assert!(close(area(&found[0]), 12.0));
    assert!(regions(&[(0, line([0.0, 0.0], [1.0, 0.0]))]).is_empty());
}

#[test]
fn a_circle_in_a_square_is_a_hole_and_a_region() {
    let mut curves = rectangle(0, -5.0, -5.0, 5.0, 5.0);
    curves.push((4, Curve::Circle { center: [1.0, 0.5], radius: 2.0 }));
    let found = regions(&curves);
    assert_eq!(found.len(), 2);
    found.iter().for_each(assert_closed);
    let disc = 4.0 * PI;
    assert_eq!(areas(&found).len(), 2);
    assert!(close(areas(&found)[0], disc));
    assert!(close(areas(&found)[1], 100.0 - disc));
    let square = found.iter().find(|r| r.holes.len() == 1).unwrap();
    assert_eq!(square.name(), [(0, true), (1, true), (2, true), (3, true), (4, false)]);
}

#[test]
fn nested_holes_go_to_the_smallest_region_around_them() {
    let mut curves = rectangle(0, 0.0, 0.0, 10.0, 10.0);
    curves.push((4, Curve::Circle { center: [5.0, 5.0], radius: 4.0 }));
    curves.extend(rectangle(5, 4.0, 4.0, 6.0, 6.0));
    let found = regions(&curves);
    assert_eq!(found.len(), 3);
    found.iter().for_each(assert_closed);
    assert!(found.iter().all(|r| r.holes.len() <= 1));
    let disc = 16.0 * PI;
    let a = areas(&found);
    assert!(close(a[0], 4.0));
    assert!(close(a[1], disc - 4.0));
    assert!(close(a[2], 100.0 - disc));
}

#[test]
fn crossing_rectangles_split_into_three() {
    let mut curves = rectangle(0, 0.0, 0.0, 4.0, 4.0);
    curves.extend(rectangle(4, 2.0, 2.0, 6.0, 6.0));
    let found = regions(&curves);
    found.iter().for_each(assert_closed);
    let a = areas(&found);
    assert_eq!(a.len(), 3);
    assert!(close(a[0], 4.0) && close(a[1], 12.0) && close(a[2], 12.0));
}

#[test]
fn a_slot_of_lines_and_arcs() {
    // Two half circles joined by two lines, the arcs drawn either way.
    let curves = [
        (0, line([0.0, -1.0], [4.0, -1.0])),
        (1, Curve::Arc { center: [4.0, 0.0], radius: 1.0, start: -PI / 2.0, sweep: PI }),
        (2, line([4.0, 1.0], [0.0, 1.0])),
        (3, Curve::Arc { center: [0.0, 0.0], radius: 1.0, start: 3.0 * PI / 2.0, sweep: -PI }),
    ];
    let found = regions(&curves);
    assert_eq!(found.len(), 1);
    assert_closed(&found[0]);
    assert!(close(area(&found[0]), 8.0 + PI));
}

#[test]
fn a_line_across_a_circle_halves_it() {
    let curves = [
        (0, Curve::Circle { center: [0.0, 0.0], radius: 3.0 }),
        (1, line([-5.0, 0.0], [5.0, 0.0])),
    ];
    let found = regions(&curves);
    assert_eq!(found.len(), 2);
    found.iter().for_each(assert_closed);
    for r in &found {
        assert!(close(area(r), 4.5 * PI));
        assert_eq!(tags(r), vec![0, 1]);
    }
    // The halves run the line opposite ways, which tells their names apart.
    assert_ne!(found[0].name(), found[1].name());
}

#[test]
fn a_line_tangent_to_a_circle_leaves_it_whole() {
    let curves = [
        (0, Curve::Circle { center: [0.0, 0.0], radius: 1.0 }),
        (1, line([-2.0, 1.0], [2.0, 1.0])),
    ];
    let found = regions(&curves);
    assert_eq!(found.len(), 1);
    assert!(close(area(&found[0]), PI));
}

#[test]
fn circles_touching_inside_bound_a_crescent() {
    let curves = [
        (0, Curve::Circle { center: [0.0, 0.0], radius: 2.0 }),
        (1, Curve::Circle { center: [1.0, 0.0], radius: 1.0 }),
    ];
    let found = regions(&curves);
    found.iter().for_each(assert_closed);
    let a = areas(&found);
    assert_eq!(a.len(), 2);
    assert!(close(a[0], PI) && close(a[1], 3.0 * PI));
}

#[test]
fn a_ray_through_joints_counts_once() {
    // A diamond whose corners lie at the probe's height, around a hole
    // whose first point does too.
    let mut curves = vec![
        (0, line([0.0, -4.0], [4.0, 0.0])),
        (1, line([4.0, 0.0], [0.0, 4.0])),
        (2, line([0.0, 4.0], [-4.0, 0.0])),
        (3, line([-4.0, 0.0], [0.0, -4.0])),
    ];
    curves.push((4, Curve::Arc { center: [0.0, 0.0], radius: 1.0, start: 0.0, sweep: TAU / 2.0 }));
    curves.push((5, Curve::Arc { center: [0.0, 0.0], radius: 1.0, start: TAU / 2.0, sweep: TAU / 2.0 }));
    let found = regions(&curves);
    let a = areas(&found);
    assert_eq!(a.len(), 2);
    assert!(close(a[0], PI) && close(a[1], 32.0 - PI));
}

#[test]
fn a_filled_region_covers_it_and_holds_what_lies_inside() {
    let mut curves = rectangle(1, 0.0, 0.0, 4.0, 4.0);
    curves.push((5, Curve::Circle { center: [2.0, 2.0], radius: 1.0 }));
    let found = regions(&curves);
    let square = found.iter().find(|r| !r.holes.is_empty()).unwrap();
    let filled = square.filled(0.01);
    let covered: f64 = (filled.triangles.iter())
        .map(|t| {
            let [a, b, c] = t.map(|i| filled.points[i as usize]);
            ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])) / 2.0
        })
        .sum();
    // The hole's chords lie inside the circle, so a little more is covered.
    assert!(covered > 16.0 - PI && covered < 16.0 - PI + 0.05, "{covered}");
    assert!(filled.contains([0.5, 0.5]));
    assert!(!filled.contains([2.0, 2.0]), "the hole");
    assert!(!filled.contains([5.0, 1.0]));
}

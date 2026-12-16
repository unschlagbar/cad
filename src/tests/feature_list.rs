use iron_oxide::ui::{ListRow, ToolIcon, Tone};

use crate::app::feature_list::feature_rows;
use crate::doc::{BodyId, Combine, Command, Derived, Document, Extrude, FeatureKind, Op, SketchFeature, SketchPlane};
use crate::kernel::Shape;
use crate::math::{Transform, Vec3};
use crate::sketch::{Anchor, Sketch};
use crate::ui::icons;

/// A box, a rectangle sketched on the top plane, an extrude of it joined to
/// the box, and a union with a body that does not exist.
fn part() -> Document {
    let mut doc = Document::default();
    let block = doc.new_solid(Shape::Box { size: Vec3::ONE }, Transform::IDENTITY);
    let body = block.id.body();
    assert!(doc.commit(doc.adding(vec![block])));
    let mut sketch = Sketch::new();
    sketch.draw_rectangle(Anchor::Free([0.0, 0.0]), Anchor::Free([4.0, 2.0])).unwrap();
    let plane = SketchPlane::Placed(Transform::IDENTITY);
    let sketch = doc.new_feature(FeatureKind::Sketch(SketchFeature { plane, sketch, references: Default::default() }));
    let sketch_id = sketch.id;
    assert!(doc.commit(doc.adding(vec![sketch])));
    let regions = doc.regions(sketch_id).iter().map(|r| r.name.clone()).collect();
    let op = Combine::With(Op::Union, body);
    let extrude = Extrude { sketch: sketch_id, regions, from: 0.0, to: 1.0, op, through: false };
    let extrude = doc.new_feature(FeatureKind::Extrude(extrude));
    assert!(doc.commit(doc.adding(vec![extrude])));
    let union = doc.new_feature(FeatureKind::Boolean { op: Op::Union, target: body, tool: BodyId(999) });
    assert!(doc.commit(doc.adding(vec![union])));
    doc
}

fn labels(rows: &[ListRow]) -> Vec<&str> {
    rows.iter().map(|row| row.label.as_str()).collect()
}

/// Each feature by its kind and number, with its command's icon; the
/// marker at the end; a feature the evaluation left out in the error colour
/// with the reason.
#[test]
fn each_feature_is_a_row_and_the_marker_follows_them() {
    let doc = part();
    let derived = Derived::new(|| {});
    let rows = feature_rows(&doc, &derived);
    assert_eq!(labels(&rows), ["Box 1", "Sketch 1", "Extrude 1", "Union 1", "Rollback"]);
    assert_eq!(rows[2].icon, Some(ToolIcon::Lines(icons::EXTRUDE)));
    assert_eq!(rows[1].icon, Some(ToolIcon::Glyph(icons::SKETCH)));
    assert_eq!(rows[4].icon, Some(ToolIcon::Lines(icons::ROLLBACK)));
    let tones: Vec<Tone> = rows.iter().map(|row| row.tone).collect();
    assert_eq!(tones, [Tone::Normal, Tone::Normal, Tone::Normal, Tone::Error, Tone::Dimmed]);
    assert_eq!(rows[3].tooltip, "Left out: its body is gone");
    assert!(rows[..3].iter().all(|row| row.tooltip.is_empty()));
}

/// Rows past the marker are dimmed, an error among them too, and nothing
/// past it computes.
#[test]
fn rows_past_the_marker_are_dimmed() {
    let mut doc = part();
    assert!(doc.commit(Command::SetRollback(2)));
    let mut derived = Derived::new(|| {});
    derived.update(&doc);
    let rows = feature_rows(&doc, &derived);
    assert_eq!(labels(&rows), ["Box 1", "Sketch 1", "Rollback", "Extrude 1", "Union 1"]);
    let tones: Vec<Tone> = rows.iter().map(|row| row.tone).collect();
    assert_eq!(tones, [Tone::Normal, Tone::Normal, Tone::Dimmed, Tone::Dimmed, Tone::Dimmed]);
    assert!(rows.iter().all(|row| row.detail.is_empty()));
}

/// The last feature of a body says "computing" while its result is being
/// computed, and nothing once it came.
#[test]
fn the_last_feature_of_a_body_says_while_it_computes() {
    let doc = part();
    let mut derived = Derived::new(|| {});
    derived.update(&doc);
    let rows = feature_rows(&doc, &derived);
    let details: Vec<&str> = rows.iter().map(|row| row.detail.as_str()).collect();
    assert_eq!(details, ["", "", "computing", "", ""]);
    derived.wait();
    derived.receive();
    assert!(feature_rows(&doc, &derived).iter().all(|row| row.detail.is_empty()));
}

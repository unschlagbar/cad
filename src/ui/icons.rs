//! Icons are characters of the UI font: Lucide glyphs at their code points
//! (`codepoints.json` of Lucide's font release), merged in from the atlas's
//! `Icons` variant. `font/icons.charset` must list each one. Where Lucide
//! has no fitting glyph, an icon is strokes (`ToolIcon::Lines`).

use iron_oxide::ui::IconStroke;

/// A flat profile with an arrow up out of it.
pub const EXTRUDE: &[IconStroke] = &[
    IconStroke::Line([-1.0, 0.6], [0.0, 1.0]),
    IconStroke::Line([0.0, 1.0], [1.0, 0.6]),
    IconStroke::Line([1.0, 0.6], [0.0, 0.2]),
    IconStroke::Line([0.0, 0.2], [-1.0, 0.6]),
    IconStroke::Line([0.0, 0.6], [0.0, -1.0]),
    IconStroke::Line([0.0, -1.0], [-0.4, -0.6]),
    IconStroke::Line([0.0, -1.0], [0.4, -0.6]),
];

pub const REVOLVE: &[IconStroke] = &[
    IconStroke::Line([0.0, -1.0], [0.0, 1.0]),
    IconStroke::Arc { center: [0.0, 0.0], radius: 0.75, start: -2.2, sweep: 4.4 },
    IconStroke::Line([-0.45, 0.6], [-0.75, 0.25]),
    IconStroke::Line([-0.45, 0.6], [-0.85, 0.75]),
];

/// A dashed line across.
pub const CONSTRUCTION: &[IconStroke] = &[
    IconStroke::Line([-1.0, 1.0], [-0.5, 0.5]),
    IconStroke::Line([-0.25, 0.25], [0.25, -0.25]),
    IconStroke::Line([0.5, -0.5], [1.0, -1.0]),
];

/// Two lines of a corner, one torn off it, its end a dot.
pub const DETACH: &[IconStroke] = &[
    IconStroke::Line([-1.0, 0.8], [-0.2, -0.7]),
    IconStroke::Line([0.35, -0.35], [1.0, 0.8]),
    IconStroke::Dot { center: [0.35, -0.35], radius: 0.2 },
];

/// A bar across with a grip on each end: the rollback marker.
pub const ROLLBACK: &[IconStroke] = &[
    IconStroke::Line([-1.0, 0.0], [1.0, 0.0]),
    IconStroke::Line([-1.0, -0.4], [-1.0, 0.4]),
    IconStroke::Line([1.0, -0.4], [1.0, 0.4]),
];

pub const HOUSE: char = '\u{e0f5}';
pub const AXES: char = '\u{e2fe}';
pub const BOX: char = '\u{e061}';
pub const UNDO: char = '\u{e2a1}';
pub const REDO: char = '\u{e2a0}';
pub const SKETCH: char = '\u{e4f1}';
pub const HOLE: char = '\u{e345}';
pub const DIFFERENCE: char = '\u{e659}';
pub const UNION: char = '\u{e65a}';
pub const INTERSECTION: char = '\u{e658}';
pub const IMPORT: char = '\u{e0c5}';
pub const EXPORT: char = '\u{e0c8}';
pub const LINE: char = '\u{e51d}';
pub const CIRCLE: char = '\u{e076}';
pub const ARC: char = '\u{e38b}';
pub const RECTANGLE: char = '\u{e376}';
pub const DIMENSION: char = '\u{e662}';
pub const CONSTRAIN: char = '\u{e102}';
pub const FINISH: char = '\u{e06c}';
pub const SEARCH: char = '\u{e151}';
pub const SELECT: char = '\u{e1c3}';

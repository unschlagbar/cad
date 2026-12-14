//! cad's look ("Forge", `PLAN_M1.md` Section 4): a dark warm frame around a
//! mid-grey viewport and one orange-red accent. The theme iron_oxide's widgets
//! draw with, and the colours of the panels built here.

use iron_oxide::{
    graphics::formats::RGBA,
    ui::{Metrics, Palette, Theme},
};

/// The side panel, the status bar and floating panels.
pub const PANEL: RGBA = RGBA::rgb(0x1e, 0x1d, 0x1b);
/// Fields and controls at rest: a step above the panel, so a control never
/// reads as a label with a box around it.
pub const FIELD: RGBA = RGBA::rgb(0x27, 0x25, 0x23);
/// Hairlines framing panels and fields.
pub const BORDER: RGBA = RGBA::rgb(0x31, 0x2f, 0x2c);
pub const DIM: RGBA = RGBA::rgb(0x94, 0x8c, 0x84);
/// An item listed in a selection field.
pub const ITEM: RGBA = RGBA::rgb(0x33, 0x30, 0x2d);
/// A selection field's fill while it takes picks: the field toward the accent.
pub const PICKING: RGBA = RGBA::rgb(0x36, 0x27, 0x22);
/// What is on, chosen or wants the eye. Selection in the viewport has its
/// own colours (`shaders/body.slang`).
pub const ACCENT: RGBA = RGBA::rgb(0xe8, 0x5a, 0x3c);
/// The keyboard focus: the one cool colour, kept to small marks so the greys
/// stay warm.
pub const FOCUS: RGBA = RGBA::rgb(0x6a, 0xc8, 0xd4);
/// Corner radius of controls and panels, in logical pixels.
pub const CORNER: f32 = 3.0;

pub fn theme() -> Theme {
    Theme {
        colors: Palette {
            surface: FIELD,
            surface_hover: RGBA::rgb(0x2f, 0x2d, 0x2a),
            border: BORDER,
            border_hover: RGBA::rgb(0x46, 0x43, 0x3f),
            accent: ACCENT,
            on_accent: RGBA::grey(0xff),
            track: RGBA::rgb(0x3a, 0x37, 0x34),
            text: RGBA::rgb(0xee, 0xea, 0xe5),
            dim: DIM,
            disabled: RGBA::rgb(0x5e, 0x56, 0x50),
            tooltip: FIELD,
            tooltip_border: RGBA::rgb(0x3a, 0x37, 0x34),
            focus: FOCUS,
            error: RGBA::rgb(0xe0, 0x5a, 0x4f),
            shadow: RGBA::rgba(0, 0, 0, 0x80),
        },
        metrics: Metrics {
            font_size: 13.0,
            small_font_size: 11.0,
            icon_size: 15.0,
            control_height: 24.0,
            tool_button: 32.0,
            row_height: 22.0,
            corner: CORNER,
            popup_corner: CORNER,
            scrollbar: 8.0,
            divider: 5.0,
        },
    }
}

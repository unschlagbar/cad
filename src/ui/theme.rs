//! cad's look: the theme iron_oxide's widgets draw with, and the colours of
//! the panels built here.

use iron_oxide::{
    graphics::formats::RGBA,
    ui::{Metrics, Palette, Theme},
};

pub const PANEL: RGBA = RGBA::grey(0x1c);
pub const FIELD: RGBA = RGBA::grey(0x26);
pub const BORDER: RGBA = RGBA::grey(0x3a);
pub const DIM: RGBA = RGBA::grey(0x8c);

pub fn theme() -> Theme {
    Theme {
        colors: Palette {
            surface: FIELD,
            surface_hover: RGBA::grey(0x2e),
            border: BORDER,
            border_hover: RGBA::grey(0x50),
            accent: RGBA::rgb(0x2f, 0x6f, 0xe4),
            on_accent: RGBA::grey(0xf0),
            track: RGBA::grey(0x44),
            text: RGBA::grey(0xe6),
            dim: DIM,
            disabled: RGBA::grey(0x5c),
            tooltip: RGBA::grey(0x30),
            tooltip_border: RGBA::grey(0x48),
            focus: RGBA::rgb(0x4d, 0x8d, 0xff),
            shadow: RGBA::rgba(0, 0, 0, 0x60),
        },
        metrics: Metrics {
            font_size: 13.0,
            small_font_size: 12.0,
            icon_size: 16.0,
            control_height: 28.0,
            row_height: 24.0,
            corner: 4.0,
            popup_corner: 6.0,
            scrollbar: 10.0,
            divider: 5.0,
        },
    }
}

use iron_oxide::ui::ArteryFont;

use crate::{
    app::{FONT, FONT_NAME, ICON_FONT},
    ui::icons,
};

/// Text a CAD user types or reads (umlauts, units, symbols) and every icon
/// must not fall back to the replacement glyph. Inter has no ⌀; ∅ stands in.
#[test]
fn font_covers_cad_text() {
    let font = ArteryFont::parse(FONT).unwrap();
    let font = font.combined(&[FONT_NAME, ICON_FONT]).unwrap();
    let wanted = "äöüÄÖÜßøØ°±µ²³×÷≈≤≥€…–—’“”‘´·½¼∅Δπ";
    let ascii = (' '..='~').collect::<String>();
    let missing: String = wanted
        .chars()
        .chain(ascii.chars())
        .chain([
            icons::HOUSE,
            icons::AXES,
            icons::BOX,
            icons::UNDO,
            icons::REDO,
        ])
        .filter(|&c| !font.has_glyph(c))
        .collect();
    assert!(missing.is_empty(), "missing glyphs: {missing}");
}

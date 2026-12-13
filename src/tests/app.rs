use iron_oxide::ui::{ArteryFont, ToolIcon};

use crate::{
    app::{FONT, FONT_NAME, ICON_FONT, commands},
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
        .chain(toolbar_icons())
        .filter(|&c| !font.has_glyph(c))
        .collect();
    assert!(missing.is_empty(), "missing glyphs: {missing}");
}

/// Every toolbar button's glyph, in both modes.
fn toolbar_icons() -> Vec<char> {
    let mut icons = Vec::new();
    for sketching in [false, true] {
        let (groups, _) = commands::toolbar(sketching);
        for &action in groups.iter().flat_map(|group| group.iter()) {
            match commands::icon(action, sketching) {
                Some(ToolIcon::Glyph(glyph)) => icons.push(glyph),
                Some(ToolIcon::Lines(strokes)) => assert!(!strokes.is_empty(), "{action:?} draws nothing"),
                None => panic!("{action:?} has no icon"),
            }
        }
    }
    icons
}

/// The search offers each command once, never itself, and every command it
/// offers has a name of its own.
#[test]
fn search_lists_each_command_once() {
    for sketching in [false, true] {
        let actions = commands::searchable(sketching);
        assert!(!actions.contains(&crate::app::shortcuts::Action::Search));
        let mut names: Vec<&str> = actions.iter().map(|&a| commands::name(a, sketching)).collect();
        let count = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), count, "a name is doubled: {names:?}");
    }
}

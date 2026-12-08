//! The application's panels.

use iron_oxide::{
    node, rect,
    ui::{
        Align, Button, Canvas, Container, Dropdown, ElementFlags, FlexAxis, Layer, MenuEntry,
        NumberField, ScrollAxes, ScrollPanel, Section, Segmented, Splitter, Text, TextInput,
        Toggle, Ui, UiElement, UiUnit,
    },
};

use crate::{
    doc::{Command, Document},
    render::{Display, Unit, VIEWPORT_CANVAS},
};

/// The messages of the widgets' events.
pub const CUBE_EDGE: u16 = 1;
pub const RESET_VIEW: u16 = 2;
pub const DIMENSIONS: u16 = 3;
pub const GIZMO: u16 = 4;
pub const UNITS: u16 = 5;
pub const DECIMALS: u16 = 6;
pub const CONTEXT_MENU: u16 = 7;

pub mod icons;
mod theme;

pub use theme::theme;
use theme::{BORDER, DIM, FIELD, PANEL};

/// The ids of the context menu's items.
pub mod menu {
    pub const RESET_VIEW: u16 = 1;
    pub const VIEW_TOP: u16 = 2;
    pub const VIEW_FRONT: u16 = 3;
    pub const VIEW_RIGHT: u16 = 4;
    pub const VIEW_ISO: u16 = 5;
    pub const DIMENSIONS: u16 = 6;
    pub const UNDO: u16 = 7;
    pub const REDO: u16 = 8;
    pub const PANEL: u16 = 9;
    /// The cube edge presets, `EDGE + i` for `EDGE_PRESETS[i]`.
    pub const EDGE: u16 = 100;
}

/// Cube edge lengths the context menu offers.
pub const EDGE_PRESETS: [f64; 3] = [1.0, 2.0, 5.0];

const CUBE_EDGE_FIELD: &str = "cube edge";
const STATUS: &str = "status";
const DIMENSIONS_TOGGLE: &str = "dimensions";
const GIZMO_TOGGLE: &str = "gizmo";
const UNITS_CONTROL: &str = "units";
const DECIMALS_CONTROL: &str = "decimals";
const SPLIT: &str = "split";
const HISTORY: &str = "history";

/// Logical pixels.
const GROUP_GAP: f32 = 14.0;
const PANEL_WIDTH: f32 = 280.0;
const PANEL_MIN: f32 = 200.0;
const HISTORY_HEIGHT: f32 = 140.0;

fn field_frame() -> Container {
    Container {
        width: UiUnit::Relative(1.0),
        height: UiUnit::Fit,
        padding: rect!(8, 8),
        color: FIELD,
        border: [1; 4],
        border_color: BORDER,
        flex_axis: FlexAxis::Horizontal,
        ..Default::default()
    }
}

fn label(text: &str) -> Text {
    Text {
        text: text.into(),
        ..Default::default()
    }
}

/// The status line shows values that change during a drag; equal digits keep it still.
fn status_line() -> Text {
    let mut text = label("");
    text.layout.tabular_digits = true;
    text
}

/// A caption above a control.
fn caption(text: &str) -> UiElement {
    node!(label(text), flags(ElementFlags::Transparent))
}

fn gap(height: f32) -> UiElement {
    node!(
        Container {
            width: UiUnit::FILL,
            height: UiUnit::Px(height),
            ..Default::default()
        },
        flags(ElementFlags::Transparent)
    )
}

/// A collapsible group of the side panel.
fn section(title: &str, body: Vec<UiElement>) -> UiElement {
    let mut body = body;
    body.push(gap(GROUP_GAP * 0.5));
    Section::new(title, true).into_element("", body)
}

pub fn build(ui: &mut Ui, doc: &Document, display: &Display) {
    let mut input = TextInput::default();
    input.placeholder = "type here";

    let edge_text = TextInput::default();
    let edge = NumberField {
        frame: field_frame(),
        value: doc.cube_edge(),
        min: 0.01,
        speed: 0.01,
        step: 0.5,
        message: CUBE_EDGE,
        ..Default::default()
    }
    .into_element(CUBE_EDGE_FIELD, edge_text)
    .with_tooltip("Drag to change, double click to type", "");

    let mut dimensions = Toggle::checkbox("Dimensions", display.dimensions);
    dimensions.message = DIMENSIONS;
    let mut gizmo = Toggle::switch("Gizmo", display.gizmo);
    gizmo.message = GIZMO;
    let mut units = Segmented::new(&["mm", "cm", "in"], unit_index(display.unit));
    units.width = UiUnit::FILL;
    units.message = UNITS;
    let mut decimals = Dropdown::new(&["0", "0.0", "0.00", "0.000"], display.decimals);
    decimals.message = DECIMALS;

    let reset = node!(
        Button {
            width: UiUnit::FILL,
            height: UiUnit::Fit,
            color: FIELD,
            border: [1; 4],
            border_color: BORDER,
            corner: [UiUnit::Px(4.0); 4],
            padding: rect!(7, 10),
            message: RESET_VIEW,
            ..Default::default()
        },
        node!(
            Text {
                align: Align::Center,
                ..label("Reset view")
            },
            flags(ElementFlags::Transparent)
        )
    )
    .with_tooltip("Back to the starting view", "Home");

    let history = node!(
        Container {
            width: UiUnit::FILL,
            height: UiUnit::Px(HISTORY_HEIGHT),
            color: FIELD,
            border: [1; 4],
            border_color: BORDER,
            ..Default::default()
        },
        flags(ElementFlags::Transparent),
        node!(
            ScrollPanel {
                padding: rect!(6, 8),
                axes: ScrollAxes::Both,
                ..Default::default()
            },
            name(HISTORY)
        )
    );

    let panel = node!(
        Container {
            width: UiUnit::FILL,
            height: UiUnit::FILL,
            color: PANEL,
            ..Default::default()
        },
        flags(ElementFlags::Transparent),
        node!(
            ScrollPanel {
                padding: rect!(12),
                ..Default::default()
            },
            section(
                "Text",
                vec![node!(
                    field_frame(),
                    flags(ElementFlags::Transparent),
                    node!(input)
                )]
            ),
            section("Cube", vec![caption("Edge"), edge]),
            section(
                "Display",
                vec![
                    node!(dimensions, name(DIMENSIONS_TOGGLE))
                        .with_tooltip("Show the edge dimension", ""),
                    node!(gizmo, name(GIZMO_TOGGLE)).with_tooltip("Show the axis gizmo", ""),
                    gap(GROUP_GAP * 0.5),
                    caption("Units"),
                    node!(units, name(UNITS_CONTROL)),
                    gap(GROUP_GAP * 0.5),
                    caption("Precision"),
                    node!(decimals, name(DECIMALS_CONTROL))
                        .with_tooltip("Decimals of dimensions", ""),
                ]
            ),
            section("View", vec![reset]),
            section("History", vec![history])
        )
    );

    let body = node!(
        Splitter {
            width: UiUnit::FILL,
            size: PANEL_WIDTH,
            min: PANEL_MIN,
            ..Default::default()
        },
        name(SPLIT),
        panel,
        node!(Canvas {
            id: VIEWPORT_CANVAS,
            ..Default::default()
        })
    );
    let status_bar = node!(
        Container {
            width: UiUnit::FILL,
            height: UiUnit::Fit,
            color: PANEL,
            border: [0, 1, 0, 0],
            border_color: BORDER,
            padding: rect!(5, 12),
            flex_axis: FlexAxis::Horizontal,
            ..Default::default()
        },
        flags(ElementFlags::Transparent),
        node!(
            status_line(),
            name(STATUS),
            flags(ElementFlags::Transparent)
        )
    );
    ui.add_child_to_root(
        node!(
            Container {
                width: UiUnit::FILL,
                height: UiUnit::FILL,
                flex_axis: FlexAxis::Vertical,
                ..Default::default()
            },
            flags(ElementFlags::Transparent),
            body,
            status_bar
        ),
        Layer::Base,
    );
    show_history(ui, doc, display);
}

/// Shows or hides the side panel.
pub fn toggle_panel(ui: &mut Ui) {
    if let Some(split) = ui.get_element_by_name(SPLIT) {
        Splitter::set_collapsed(ui, split, !Splitter::is_collapsed(split));
    }
}

pub fn panel_shown(ui: &mut Ui) -> bool {
    ui.get_element_by_name(SPLIT)
        .is_some_and(|split| !Splitter::is_collapsed(split))
}

/// Lists the document's undo history, the newest step in view.
pub fn show_history(ui: &mut Ui, doc: &Document, display: &Display) {
    let Some(mut list) = ui.get_element_by_name(HISTORY) else {
        return;
    };
    ui.remove_all_elements(list);
    let mut empty = true;
    for (i, (command, done)) in doc.history().enumerate() {
        let text = match command {
            Command::SetCubeEdge(edge) => format!(
                "{}. Set cube edge to {:.*} {}",
                i + 1,
                display.decimals,
                display.unit.length(edge),
                display.unit.symbol()
            ),
        };
        let mut row = label(&text);
        if !done {
            row.color = DIM;
        }
        ui.add_child(node!(row, flags(ElementFlags::Transparent)), list);
        empty = false;
    }
    if empty {
        let mut row = label("Nothing to undo");
        row.color = DIM;
        ui.add_child(node!(row, flags(ElementFlags::Transparent)), list);
    }
    list.downcast_mut::<ScrollPanel>(ui).scroll_offset.y = f32::MIN;
}

fn unit_index(unit: Unit) -> usize {
    Unit::ALL.iter().position(|u| *u == unit).unwrap()
}

/// The viewport's context menu.
pub fn context_menu(doc: &Document, display: &Display, panel: bool) -> Vec<MenuEntry> {
    let edges = EDGE_PRESETS
        .iter()
        .enumerate()
        .map(|(i, edge)| {
            MenuEntry::item(format!("{edge} mm"), menu::EDGE + i as u16)
                .checked(*edge == doc.cube_edge())
        })
        .collect();
    vec![
        MenuEntry::item("Reset view", menu::RESET_VIEW)
            .shortcut("Home")
            .icon(icons::HOUSE),
        MenuEntry::submenu(
            "View",
            vec![
                MenuEntry::item("Top", menu::VIEW_TOP),
                MenuEntry::item("Front", menu::VIEW_FRONT),
                MenuEntry::item("Right", menu::VIEW_RIGHT),
                MenuEntry::Separator,
                MenuEntry::item("Isometric", menu::VIEW_ISO),
            ],
        )
        .icon(icons::AXES),
        MenuEntry::submenu("Cube edge", edges).icon(icons::BOX),
        MenuEntry::item("Dimensions", menu::DIMENSIONS).checked(display.dimensions),
        MenuEntry::item("Side panel", menu::PANEL)
            .shortcut("N")
            .checked(panel),
        MenuEntry::Separator,
        MenuEntry::item("Undo", menu::UNDO)
            .shortcut("Ctrl+Z")
            .icon(icons::UNDO)
            .enabled(doc.can_undo()),
        MenuEntry::item("Redo", menu::REDO)
            .shortcut("Ctrl+Y")
            .icon(icons::REDO)
            .enabled(doc.can_redo()),
    ]
}

/// Shows `text` in the status line.
pub fn show_status(ui: &mut Ui, text: &str) {
    if let Some(mut status) = ui.get_element_by_name(STATUS)
        && status.downcast_mut::<Text>(ui).set_text(text)
    {
        ui.layout_changed();
    }
}

/// Shows the document's values in the fields, after a change that did not
/// come from them, such as undo.
pub fn show_document(ui: &mut Ui, doc: &Document) {
    if let Some(field) = ui.get_element_by_name(CUBE_EDGE_FIELD) {
        NumberField::set_value(ui, field, doc.cube_edge());
    }
}

/// Shows the display settings in their controls, after a change that did not
/// come from them, such as the context menu.
pub fn show_display(ui: &mut Ui, display: &Display) {
    if let Some(toggle) = ui.get_element_by_name(DIMENSIONS_TOGGLE) {
        Toggle::set_on(ui, toggle, display.dimensions);
    }
    if let Some(toggle) = ui.get_element_by_name(GIZMO_TOGGLE) {
        Toggle::set_on(ui, toggle, display.gizmo);
    }
    if let Some(units) = ui.get_element_by_name(UNITS_CONTROL) {
        Segmented::set_selected(ui, units, unit_index(display.unit));
    }
    if let Some(decimals) = ui.get_element_by_name(DECIMALS_CONTROL) {
        Dropdown::set_selected(ui, decimals, display.decimals);
    }
}

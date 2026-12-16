//! The application's panels.

use iron_oxide::{
    node,
    primitives::Vec2,
    rect,
    ui::{
        Absolute, Align, Button, Canvas, CaptionAction, CaptionButton, Container, Dropdown,
        ElementFlags, FlexAlign, FlexAxis, Layer, ListRow, ListView, MenuEntry, ScrollAxes,
        ScrollPanel, Section,
        Segmented, Splitter, Text, TextInput, Toggle, Ui, UiElement, UiRef, UiUnit,
    },
};

use crate::{
    doc::{Document, PickMode, Selection},
    kernel::Shape,
    math::Vec3,
    render::{Display, OrbitCamera, Unit, VIEWPORT_CANVAS},
};

/// The messages of the widgets' events.
pub const FRAME_ALL: u16 = 2;
pub const GIZMO: u16 = 4;
pub const ANIMATE: u16 = 8;
pub const UNITS: u16 = 5;
pub const DECIMALS: u16 = 6;
/// The app's menus: the context menu and the add menu.
pub const MENU: u16 = 7;
/// The title bar's buttons.
pub const MINIMIZE: u16 = 9;
pub const MAXIMIZE: u16 = 10;
pub const CLOSE: u16 = 11;
/// The file dialogs for an import, an export, opening and saving a project.
pub const IMPORT: u16 = 12;
pub const EXPORT: u16 = 13;
pub const OPEN: u16 = 14;
pub const SAVE: u16 = 15;
/// The command search.
pub const SEARCH: u16 = 16;
/// The feature list.
pub const FEATURES: u16 = 17;
/// The toolbar's buttons, by index from here (`Toolbar`).
const TOOLBAR_BUTTONS: u16 = 500;
/// The base messages of the field panels (`FieldPanel`).
const PROPERTY_FIELDS: u16 = 1000;
const ADJUST_FIELDS: u16 = 2000;

mod fields;
pub mod icons;
mod theme;
mod toolbar;

pub use fields::{Field, FieldPanel, Row, angle_units, length_units};
pub use toolbar::{Toolbar, ToolbarButton};

pub use theme::theme;
use theme::{BORDER, CORNER, DIM, FIELD, PANEL};

/// The ids of the app's menu items.
pub mod menu {
    pub const FRAME_ALL: u16 = 1;
    pub const VIEW_TOP: u16 = 2;
    pub const VIEW_FRONT: u16 = 3;
    pub const VIEW_RIGHT: u16 = 4;
    pub const VIEW_ISO: u16 = 5;
    pub const UNDO: u16 = 7;
    pub const REDO: u16 = 8;
    pub const PANEL: u16 = 9;
    pub const ORTHOGRAPHIC: u16 = 10;
    pub const SELECT_ALL: u16 = 11;
    pub const SELECT_NONE: u16 = 12;
    pub const BOX_SELECT: u16 = 13;
    pub const DELETE: u16 = 14;
    pub const FRAME_SELECTED: u16 = 15;
    pub const IMPORT: u16 = 16;
    pub const EXPORT: u16 = 17;
    pub const OPEN: u16 = 18;
    pub const SAVE: u16 = 19;
    pub const SAVE_AS: u16 = 40;
    /// The answers to unsaved changes.
    pub const SAVE_CHANGES: u16 = 41;
    pub const DISCARD_CHANGES: u16 = 42;
    pub const KEEP_CHANGES: u16 = 43;
    pub const HOLE: u16 = 44;
    /// The pick modes, `PICK_MODE + i` for `PickMode::ALL[i]`.
    pub const PICK_MODE: u16 = 20;
    /// The add menu's shapes, `ADD + i` for `ADD_SHAPES[i]`.
    pub const ADD: u16 = 100;
    /// The constraints offered to a sketch selection, `CONSTRAIN + i` for the i-th.
    pub const CONSTRAIN: u16 = 200;
}

/// What the add menu adds, at the origin.
pub const ADD_SHAPES: [Shape; 3] = [
    Shape::Box {
        size: Vec3::new(2.0, 2.0, 2.0),
    },
    Shape::Cylinder {
        radius: 1.0,
        height: 2.0,
    },
    Shape::Sphere { radius: 1.0 },
];
const STATUS: &str = "status";
const TITLE_BAR: &str = "title bar";
const TITLE: &str = "title";
const VIEWPORT: &str = "viewport";
const MAXIMIZE_BUTTON: &str = "maximize";
const GIZMO_TOGGLE: &str = "gizmo";
const ANIMATE_TOGGLE: &str = "animate";
const UNITS_CONTROL: &str = "units";
const DECIMALS_CONTROL: &str = "decimals";
const SPLIT: &str = "split";
const HISTORY: &str = "history";
const FEATURE_LIST: &str = "features";
const PROPERTIES: &str = "properties";
const ADJUST: &str = "adjust";

/// The active body's properties, in the side panel.
pub fn properties() -> FieldPanel {
    FieldPanel::new(PROPERTIES, PROPERTY_FIELDS)
}

/// The last operation's values, in a panel over the viewport's corner.
pub fn adjust() -> FieldPanel {
    FieldPanel::new(ADJUST, ADJUST_FIELDS)
}

/// Logical pixels.
const GROUP_GAP: f32 = 14.0;
const ADJUST_WIDTH: f32 = 250.0;
/// Physical pixels: `Absolute` places by them.
const ADJUST_MARGIN: f32 = 12.0;
const PANEL_WIDTH: f32 = 280.0;
const PANEL_MIN: f32 = 200.0;
const HISTORY_HEIGHT: f32 = 140.0;
const FEATURES_HEIGHT: f32 = 220.0;
const TITLE_BAR_HEIGHT: f32 = 36.0;
const CAPTION_BUTTON_WIDTH: f32 = 46.0;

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
    let mut header = Section::new(title, true);
    header.rule = true;
    header.into_element("", body)
}

/// The window's caption, hidden until `show_title_bar`: the name, then the
/// window's buttons at the right.
fn title_bar() -> UiElement {
    let button = |action, message| {
        CaptionButton::new(
            action,
            UiUnit::Px(CAPTION_BUTTON_WIDTH),
            UiUnit::FILL,
            message,
        )
    };
    node!(
        Container {
            width: UiUnit::FILL,
            height: UiUnit::Px(TITLE_BAR_HEIGHT),
            color: PANEL,
            border: [0, 0, 1, 0],
            border_color: BORDER,
            padding: rect!(0, 0, 0, 14),
            flex_axis: FlexAxis::Horizontal,
            ..Default::default()
        },
        name(TITLE_BAR),
        flags(ElementFlags::Transparent | ElementFlags::Disabled),
        node!(
            Container {
                width: UiUnit::Fit,
                height: UiUnit::Fit,
                align_self: FlexAlign::Center,
                ..Default::default()
            },
            flags(ElementFlags::Transparent),
            node!(label("CAD"), name(TITLE), flags(ElementFlags::Transparent))
        ),
        node!(
            Container {
                width: UiUnit::Fill(1.0),
                height: UiUnit::FILL,
                ..Default::default()
            },
            flags(ElementFlags::Transparent)
        ),
        node!(button(CaptionAction::Minimize, MINIMIZE)),
        node!(
            button(CaptionAction::Maximize, MAXIMIZE),
            name(MAXIMIZE_BUTTON)
        ),
        node!(button(CaptionAction::Close, CLOSE))
    )
}

/// Shows the title bar, for a window whose system caption it replaces.
pub fn show_title_bar(ui: &mut Ui) {
    if let Some(bar) = ui.get_element_by_name(TITLE_BAR) {
        ui.set_shown(bar, true);
    }
}

/// The title bar, while it is shown.
pub fn title_bar_element(ui: &mut Ui) -> Option<UiRef> {
    ui.get_element_by_name(TITLE_BAR)
        .filter(|bar| !bar.flags.contains(ElementFlags::Disabled))
}

/// Shows the maximize button as restore while the window is maximized.
pub fn show_maximized(ui: &mut Ui, maximized: bool) {
    if let Some(button) = ui.get_element_by_name(MAXIMIZE_BUTTON) {
        CaptionButton::set_maximized(ui, button, maximized);
    }
}

pub fn build(ui: &mut Ui, doc: &Document, display: &Display) {
    let mut input = TextInput::default();
    input.placeholder = "type here";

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
            corner: [UiUnit::Px(CORNER); 4],
            padding: rect!(7, 10),
            message: FRAME_ALL,
            ..Default::default()
        },
        node!(
            Text {
                align: Align::Center,
                ..label("Frame all")
            },
            flags(ElementFlags::Transparent)
        )
    )
    .with_tooltip("Show every body", "Home");
    let mut animate = Toggle::switch("Animate views", display.animate);
    animate.message = ANIMATE;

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

    let features = node!(
        Container {
            width: UiUnit::FILL,
            height: UiUnit::Px(FEATURES_HEIGHT),
            color: FIELD,
            border: [1; 4],
            border_color: BORDER,
            ..Default::default()
        },
        flags(ElementFlags::Transparent),
        node!(ListView::new(FEATURES), name(FEATURE_LIST))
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
            section("Features", vec![features]),
            section(
                "Body",
                vec![node!(
                    Container {
                        width: UiUnit::FILL,
                        height: UiUnit::Fit,
                        ..Default::default()
                    },
                    name(PROPERTIES),
                    flags(ElementFlags::Transparent)
                )]
            ),
            section(
                "Text",
                vec![node!(
                    field_frame(),
                    flags(ElementFlags::Transparent),
                    node!(input)
                )]
            ),
            section(
                "Display",
                vec![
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
            section(
                "View",
                vec![
                    reset,
                    node!(animate, name(ANIMATE_TOGGLE))
                        .with_tooltip("Ease view changes over 150 ms", ""),
                ]
            ),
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
        node!(
            Canvas {
                id: VIEWPORT_CANVAS,
                ..Default::default()
            },
            name(VIEWPORT)
        )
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
            title_bar(),
            body,
            status_bar
        ),
        Layer::Base,
    );
    // Over the viewport's bottom left corner, as in Blender; the view widget
    // takes the top right one.
    let adjust = node!(
        Absolute {
            align: Align::BottomLeft,
            offset: Vec2::new(ADJUST_MARGIN, ADJUST_MARGIN),
            width: UiUnit::Px(ADJUST_WIDTH),
            height: UiUnit::Fit,
            color: PANEL,
            border: [1; 4],
            border_color: BORDER,
            corner: [UiUnit::Px(CORNER); 4],
            padding: rect!(8, 10),
            brackets: true,
            ..Default::default()
        },
        name(ADJUST)
    );
    let adjust = ui.add_child_to_root(adjust, Layer::Overlay);
    ui.place_over(adjust, VIEWPORT);
    show_adjust(ui, false);
    Toolbar::create(ui);
    show_history(ui, doc);
}

/// Shows or hides the last operation's panel.
pub fn show_adjust(ui: &mut Ui, shown: bool) {
    if let Some(panel) = ui.get_element_by_name(ADJUST) {
        ui.set_shown(panel, shown);
    }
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

/// Shows `rows` in the feature list (`app/feature_list.rs`).
pub fn show_features(ui: &mut Ui, rows: Vec<ListRow>) {
    if let Some(list) = ui.get_element_by_name(FEATURE_LIST) {
        ListView::replace_rows(ui, list, rows);
    }
}

/// Lists the document's undo history, the newest step in view.
pub fn show_history(ui: &mut Ui, doc: &Document) {
    let Some(mut list) = ui.get_element_by_name(HISTORY) else {
        return;
    };
    ui.remove_all_elements(list);
    let mut empty = true;
    for (i, (command, done)) in doc.history().enumerate() {
        let text = format!("{}. {command}", i + 1);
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
pub fn context_menu(
    doc: &Document,
    selection: &Selection,
    camera: &OrbitCamera,
    panel: bool,
) -> Vec<MenuEntry> {
    vec![
        MenuEntry::submenu("Add", add_menu())
            .shortcut("Shift+A")
            .icon(icons::BOX),
        MenuEntry::submenu(
            "File",
            vec![
                MenuEntry::item("Open…", menu::OPEN).shortcut("Ctrl+O"),
                MenuEntry::item("Save", menu::SAVE).shortcut("Ctrl+S"),
                MenuEntry::item("Save as…", menu::SAVE_AS).shortcut("Ctrl+Shift+S"),
                MenuEntry::Separator,
                MenuEntry::item("Import…", menu::IMPORT).shortcut("Ctrl+I"),
                MenuEntry::item("Export STL…", menu::EXPORT).shortcut("Ctrl+E"),
            ],
        ),
        MenuEntry::submenu("Select", select_menu(selection)),
        MenuEntry::item("Delete", menu::DELETE)
            .shortcut("X")
            .enabled(!selection.is_empty()),
        MenuEntry::item("Frame all", menu::FRAME_ALL)
            .shortcut("Home")
            .icon(icons::HOUSE),
        MenuEntry::item("Frame selection", menu::FRAME_SELECTED)
            .shortcut("Numpad .")
            .enabled(!selection.is_empty()),
        MenuEntry::submenu(
            "View",
            vec![
                MenuEntry::item("Top", menu::VIEW_TOP),
                MenuEntry::item("Front", menu::VIEW_FRONT),
                MenuEntry::item("Right", menu::VIEW_RIGHT),
                MenuEntry::Separator,
                MenuEntry::item("Isometric", menu::VIEW_ISO),
                MenuEntry::Separator,
                MenuEntry::item("Orthographic", menu::ORTHOGRAPHIC)
                    .shortcut("Numpad 5")
                    .checked(camera.orthographic),
            ],
        )
        .icon(icons::AXES),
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

/// What and how to select: all, none, a box, and the pick modes.
fn select_menu(selection: &Selection) -> Vec<MenuEntry> {
    let mut entries = vec![
        MenuEntry::item("All", menu::SELECT_ALL).shortcut("A"),
        MenuEntry::item("None", menu::SELECT_NONE)
            .shortcut("Alt+A")
            .enabled(!selection.is_empty()),
        MenuEntry::item("Box", menu::BOX_SELECT).shortcut("B"),
        MenuEntry::Separator,
    ];
    let keys = ["", "1", "2", "3", "4"];
    for ((mode, key), id) in PickMode::ALL.into_iter().zip(keys).zip(menu::PICK_MODE..) {
        let entry = MenuEntry::item(mode.name(), id).checked(selection.mode() == mode);
        entries.push(if key.is_empty() {
            entry
        } else {
            entry.shortcut(key)
        });
    }
    entries
}

/// The add menu: one item per shape of `ADD_SHAPES`.
pub fn add_menu() -> Vec<MenuEntry> {
    let mut entries: Vec<MenuEntry> = ADD_SHAPES
        .iter()
        .zip(menu::ADD..)
        .map(|(shape, id)| MenuEntry::item(shape.name(), id))
        .collect();
    entries.push(MenuEntry::Separator);
    entries.push(MenuEntry::item("Hole", menu::HOLE));
    entries
}

/// The constraints a sketch selection can take, by name.
pub fn constrain_menu<'a>(names: impl Iterator<Item = &'a str>) -> Vec<MenuEntry> {
    names.zip(menu::CONSTRAIN..).map(|(name, id)| MenuEntry::item(name, id)).collect()
}

/// What to do with unsaved changes in `name` before going on.
pub fn unsaved_menu(name: &str) -> Vec<MenuEntry> {
    vec![
        MenuEntry::item(format!("{name} has unsaved changes"), 0).enabled(false),
        MenuEntry::Separator,
        MenuEntry::item("Save", menu::SAVE_CHANGES),
        MenuEntry::item("Don't save", menu::DISCARD_CHANGES),
        MenuEntry::item("Cancel", menu::KEEP_CHANGES).shortcut("Esc"),
    ]
}

/// Shows `text` as the title bar's name.
pub fn show_title(ui: &mut Ui, text: &str) {
    if let Some(mut title) = ui.get_element_by_name(TITLE)
        && title.downcast_mut::<Text>(ui).set_text(text)
    {
        ui.layout_changed();
    }
}

/// Shows `text` in the status line.
pub fn show_status(ui: &mut Ui, text: &str) {
    if let Some(mut status) = ui.get_element_by_name(STATUS)
        && status.downcast_mut::<Text>(ui).set_text(text)
    {
        ui.layout_changed();
    }
}

/// Shows the display settings in their controls, after a change that did not
/// come from them, such as the context menu.
pub fn show_display(ui: &mut Ui, display: &Display) {
    if let Some(toggle) = ui.get_element_by_name(GIZMO_TOGGLE) {
        Toggle::set_on(ui, toggle, display.gizmo);
    }
    if let Some(toggle) = ui.get_element_by_name(ANIMATE_TOGGLE) {
        Toggle::set_on(ui, toggle, display.animate);
    }
    if let Some(units) = ui.get_element_by_name(UNITS_CONTROL) {
        Segmented::set_selected(ui, units, unit_index(display.unit));
    }
    if let Some(decimals) = ui.get_element_by_name(DECIMALS_CONTROL) {
        Dropdown::set_selected(ui, decimals, display.decimals);
    }
}

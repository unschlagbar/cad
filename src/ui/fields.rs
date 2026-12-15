//! Panels of fields that show values of the model: the active body's
//! properties and the last operation's values. A field is named by a
//! [`Field`], which its events carry in their message: a number field shows
//! its value in the display unit, degrees or as a factor, a choice the
//! index of its option, a switch 1 or 0, and a pick field names what an
//! operation takes from the model and, clicked, reports a release.

use iron_oxide::{
    graphics::formats::RGBA,
    node, rect,
    ui::{
        Button, Container, ElementFlags, FlexAxis, NumberField, Segmented, Text, TextInput, Toggle, Ui, UiElement, UiUnit, Unit,
    },
};

use super::{
    caption, field_frame, gap, label,
    theme::{ACCENT, BORDER, CORNER, DIM, FIELD, ITEM, PICKING},
};
use crate::render::Display;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    /// A body's translation along axis `i`.
    Location(usize),
    /// A body's Euler angle around axis `i` (`Quat::to_euler`).
    Rotation(usize),
    Scale(usize),
    /// A shape's dimension `i` (`Shape::dimensions`).
    Dimension(usize),
    /// A move's distance along axis `i` of its space.
    Move(usize),
    /// A turn's angle.
    Turn,
    /// A scale's factor along axis `i` of its space.
    Factor(usize),
    /// A hole's diameter.
    Diameter,
    /// A hole's depth below the surface.
    Depth,
    /// An extrude's signed distance along its sketch's normal.
    Distance,
    /// An extrude's or revolve's op: new body, join, cut, intersect
    /// (`SweepOp::ALL`).
    Op,
    /// Whether an extrude runs to both sides.
    Symmetric,
    /// A revolve's angle.
    Angle,
    /// The regions an extrude or a revolve sweeps.
    Regions,
    /// A revolve's axis.
    Axis,
    /// The body an extrude's or a revolve's join, cut or intersect takes.
    Body,
    /// Whether an extrude runs by its distance or through its target.
    Extent,
}

#[derive(Clone, Copy)]
enum Quantity {
    Length,
    Angle,
    Factor,
}

/// How a field shows its value.
#[derive(Clone, Copy)]
enum Control {
    Number(Quantity),
    /// One of these options; the value is its index.
    Choice(&'static [&'static str]),
    /// On or off, with this label; the value is 1 or 0.
    Switch(&'static str),
    /// A selection field: a box listing what is picked
    /// (`FieldPanel::show_pick`); a click on it picks again.
    Pick,
}

/// Field codes in a message, past a panel's base message.
const CODES: u16 = 32;
/// The items of a selection field each have a message for their ×, past
/// the field codes: this many per field.
const ITEMS: u16 = 16;

impl Field {
    pub const LOCATION: [Field; 3] = [Field::Location(0), Field::Location(1), Field::Location(2)];
    pub const ROTATION: [Field; 3] = [Field::Rotation(0), Field::Rotation(1), Field::Rotation(2)];
    pub const SCALE: [Field; 3] = [Field::Scale(0), Field::Scale(1), Field::Scale(2)];
    pub const DIMENSIONS: [Field; 3] = [
        Field::Dimension(0),
        Field::Dimension(1),
        Field::Dimension(2),
    ];
    pub const MOVE: [Field; 3] = [Field::Move(0), Field::Move(1), Field::Move(2)];
    pub const FACTOR: [Field; 3] = [Field::Factor(0), Field::Factor(1), Field::Factor(2)];

    fn control(self) -> Control {
        match self {
            Field::Location(_) | Field::Dimension(_) | Field::Move(_) | Field::Diameter | Field::Depth | Field::Distance => {
                Control::Number(Quantity::Length)
            }
            Field::Rotation(_) | Field::Turn | Field::Angle => Control::Number(Quantity::Angle),
            Field::Scale(_) | Field::Factor(_) => Control::Number(Quantity::Factor),
            Field::Op => Control::Choice(&["New", "Join", "Cut", "Intersect"]),
            Field::Symmetric => Control::Switch("Symmetric"),
            Field::Extent => Control::Choice(&["Distance", "Through"]),
            Field::Regions | Field::Axis | Field::Body => Control::Pick,
        }
    }

    fn quantity(self) -> Option<Quantity> {
        match self.control() {
            Control::Number(quantity) => Some(quantity),
            Control::Choice(_) | Control::Switch(_) | Control::Pick => None,
        }
    }

    fn code(self) -> u16 {
        match self {
            Field::Location(i) => i as u16,
            Field::Rotation(i) => 3 + i as u16,
            Field::Scale(i) => 6 + i as u16,
            Field::Dimension(i) => 9 + i as u16,
            Field::Move(i) => 12 + i as u16,
            Field::Turn => 15,
            Field::Factor(i) => 16 + i as u16,
            Field::Diameter => 19,
            Field::Depth => 20,
            Field::Distance => 21,
            Field::Op => 22,
            Field::Symmetric => 23,
            Field::Angle => 24,
            Field::Regions => 25,
            Field::Axis => 26,
            Field::Body => 27,
            Field::Extent => 28,
        }
    }

    fn from_code(code: u16) -> Option<Field> {
        let i = |base: u16| (code - base) as usize;
        Some(match code {
            0..3 => Field::Location(i(0)),
            3..6 => Field::Rotation(i(3)),
            6..9 => Field::Scale(i(6)),
            9..12 => Field::Dimension(i(9)),
            12..15 => Field::Move(i(12)),
            15 => Field::Turn,
            16..19 => Field::Factor(i(16)),
            19 => Field::Diameter,
            20 => Field::Depth,
            21 => Field::Distance,
            22 => Field::Op,
            23 => Field::Symmetric,
            24 => Field::Angle,
            25 => Field::Regions,
            26 => Field::Axis,
            27 => Field::Body,
            28 => Field::Extent,
            _ => return None,
        })
    }

    /// `value`, in model units and radians, as the field shows it.
    pub fn shown(self, value: f64, display: &Display) -> f64 {
        match self.quantity() {
            Some(Quantity::Length) => display.unit.length(value),
            Some(Quantity::Angle) => value.to_degrees(),
            Some(Quantity::Factor) | None => value,
        }
    }

    /// The model value of `shown`.
    pub fn model(self, shown: f64, display: &Display) -> f64 {
        match self.quantity() {
            Some(Quantity::Length) => display.unit.to_mm(shown),
            Some(Quantity::Angle) => shown.to_radians(),
            Some(Quantity::Factor) | None => shown,
        }
    }

    /// The units typed values may use, as factors to the shown unit.
    pub fn units(self, display: &Display) -> Vec<Unit> {
        match self.quantity() {
            Some(Quantity::Length) => length_units(display),
            Some(Quantity::Angle) => angle_units(),
            Some(Quantity::Factor) | None => Vec::new(),
        }
    }

    /// This field's element in a panel with base message `base`.
    fn element(self, base: u16, display: &Display) -> UiElement {
        let message = base + self.code();
        match self.control() {
            Control::Number(quantity) => self.number_field(quantity, message, display).into_element("", TextInput::default()),
            Control::Choice(options) => {
                let mut choice = Segmented::new(options, 0);
                choice.width = UiUnit::FILL;
                choice.message = message;
                node!(choice)
            }
            Control::Switch(label) => {
                let mut switch = Toggle::switch(label, false);
                switch.message = message;
                node!(switch)
            }
            Control::Pick => node!(
                Button {
                    width: UiUnit::Fill(1.0),
                    height: UiUnit::Fit,
                    color: FIELD,
                    border: [1; 4],
                    border_color: BORDER,
                    corner: [UiUnit::Px(CORNER); 4],
                    padding: rect!(3, 3),
                    message,
                    ..Default::default()
                },
                node!(
                    Container { width: UiUnit::FILL, height: UiUnit::Fit, flex_axis: FlexAxis::Vertical, ..Default::default() },
                    flags(ElementFlags::Transparent)
                )
            ),
        }
    }

    fn number_field(self, quantity: Quantity, message: u16, display: &Display) -> NumberField {
        // Per pixel of drag and per Ctrl step, as shown.
        let (speed, step, min) = match (self, quantity) {
            (Field::Dimension(_) | Field::Diameter | Field::Depth, _) => (0.01, 1.0, 0.001),
            (_, Quantity::Length) => (0.01, 1.0, f64::NEG_INFINITY),
            (_, Quantity::Angle) => (0.5, 15.0, f64::NEG_INFINITY),
            (_, Quantity::Factor) => (0.01, 0.1, 0.001),
        };
        NumberField {
            frame: Container {
                width: UiUnit::Fill(1.0),
                padding: rect!(5, 6),
                ..field_frame()
            },
            min,
            speed,
            step,
            decimals: display.decimals,
            units: self.units(display),
            message,
            ..Default::default()
        }
    }
}

/// The units a typed length may use, as factors to the display unit.
pub fn length_units(display: &Display) -> Vec<Unit> {
    let length = |name, mm| Unit { name, factor: display.unit.length(mm) };
    vec![length("mm", 1.0), length("cm", 10.0), length("m", 1000.0), length("in", 25.4)]
}

/// The units a typed angle may use, as factors to degrees.
pub fn angle_units() -> Vec<Unit> {
    let angle = |name, degrees| Unit { name, factor: degrees };
    vec![angle("°", 1.0), angle("deg", 1.0), angle("rad", 180.0 / std::f64::consts::PI)]
}

/// A row of a panel: a caption (none if empty) over one field per axis or a
/// single field.
pub struct Row<'a> {
    pub caption: &'a str,
    pub fields: &'a [Field],
}

/// A panel of rows of fields inside the element named `name`, whose events
/// carry `base` plus the field's code.
pub struct FieldPanel {
    name: &'static str,
    base: u16,
    /// The fields shown and their elements' ids.
    fields: Vec<(Field, usize)>,
    /// What each selection field shows: its items and whether it picks.
    picks: Vec<(Field, Vec<String>, bool)>,
}

impl FieldPanel {
    pub const fn new(name: &'static str, base: u16) -> Self {
        Self {
            name,
            base,
            fields: Vec::new(),
            picks: Vec::new(),
        }
    }

    /// The field an event's `message` names, if it is one of this panel's.
    pub fn field(&self, message: u16) -> Option<Field> {
        let code = message.checked_sub(self.base).filter(|&c| c < CODES)?;
        Field::from_code(code)
    }

    /// Fills the panel with `title` and `rows`, the values to come from
    /// `show_values`.
    pub fn build(&mut self, ui: &mut Ui, title: &str, rows: &[Row], display: &Display) {
        let Some(panel) = self.clear(ui) else {
            return;
        };
        if !title.is_empty() {
            ui.add_child(caption(title), panel);
        }
        for row in rows {
            if !row.caption.is_empty() {
                ui.add_child(caption(row.caption), panel);
            }
            let line = node!(
                Container {
                    width: UiUnit::FILL,
                    height: UiUnit::Fit,
                    flex_axis: FlexAxis::Horizontal,
                    ..Default::default()
                },
                flags(ElementFlags::Transparent)
            );
            let Some(line) = ui.add_child(line, panel) else {
                continue;
            };
            for (i, &field) in row.fields.iter().enumerate() {
                if i > 0 {
                    ui.add_child(spacer(), line);
                }
                if let Some(element) = ui.add_child(field.element(self.base, display), line) {
                    self.fields.push((field, element.id()));
                }
            }
            ui.add_child(gap(4.0), panel);
        }
    }

    /// Shows `note` instead of fields.
    pub fn note(&mut self, ui: &mut Ui, note: &str) {
        let Some(panel) = self.clear(ui) else {
            return;
        };
        let text = Text {
            color: DIM,
            ..label(note)
        };
        ui.add_child(node!(text, flags(ElementFlags::Transparent)), panel);
    }

    /// Shows each field's `value` (model units and radians). A number field
    /// the user is changing keeps what it shows.
    pub fn show_values(&self, ui: &mut Ui, display: &Display, value: impl Fn(Field) -> f64) {
        for &(field, id) in &self.fields {
            let Some(element) = ui.get_element(id) else { continue };
            let shown = field.shown(value(field), display);
            match field.control() {
                Control::Number(_) => NumberField::set_value(ui, element, shown),
                Control::Choice(_) => Segmented::set_selected(ui, element, shown as usize),
                Control::Switch(_) => Toggle::set_on(ui, element, shown != 0.0),
                Control::Pick => {}
            }
        }
    }

    /// The selection field and the item whose × an event's `message` names.
    pub fn item(&self, message: u16) -> Option<(Field, usize)> {
        let code = message.checked_sub(self.base + CODES).filter(|&c| c < CODES * ITEMS)?;
        Some((Field::from_code(code / ITEMS)?, (code % ITEMS) as usize))
    }

    /// The message of the × of item `i` of selection field `field`.
    pub fn item_message(&self, field: Field, i: usize) -> u16 {
        self.base + CODES + field.code() * ITEMS + i as u16
    }

    /// Shows the items selection field `field` holds, each with an × where
    /// `removable`, and lit with a line asking for picks while `picking`.
    pub fn show_pick(&mut self, ui: &mut Ui, field: Field, items: &[String], removable: bool, picking: bool) {
        let shown = self.picks.iter().position(|(f, ..)| *f == field);
        if let Some(i) = shown
            && self.picks[i].1 == items
            && self.picks[i].2 == picking
        {
            return;
        }
        let id = self.fields.iter().find(|&&(f, _)| f == field).map(|&(_, id)| id);
        let Some(mut frame) = id.and_then(|id| ui.get_element(id)) else { return };
        let button = frame.downcast_mut::<Button>(ui);
        (button.border_color, button.color) = match picking {
            true => (ACCENT, PICKING),
            false => (BORDER, FIELD),
        };
        let Some(list) = frame.child(0) else { return };
        ui.remove_all_elements(list);
        if picking {
            ui.add_child(item_row("Select in the viewport", Some(DIM), false), list);
        } else if items.is_empty() {
            ui.add_child(item_row("Nothing selected", Some(DIM), false), list);
        }
        for (i, item) in items.iter().enumerate().take(ITEMS as usize) {
            let row = ui.add_child(item_row(item, None, true), list);
            if let Some(row) = row.filter(|_| removable) {
                ui.add_child(remove_button(self.item_message(field, i)), row);
            }
        }
        ui.layout_changed();
        match shown {
            Some(i) => self.picks[i] = (field, items.to_vec(), picking),
            None => self.picks.push((field, items.to_vec(), picking)),
        }
    }

    /// Starts typing into `field`, if the panel shows it.
    pub fn type_into(&self, ui: &mut Ui, field: Field) {
        let id = self.fields.iter().find(|&&(f, _)| f == field).map(|&(_, id)| id);
        if let Some(element) = id.and_then(|id| ui.get_element(id)) {
            ui.focus(element);
        }
    }

    fn clear(&mut self, ui: &mut Ui) -> Option<iron_oxide::ui::UiRef> {
        self.fields.clear();
        self.picks.clear();
        let panel = ui.get_element_by_name(self.name)?;
        ui.remove_all_elements(panel);
        Some(panel)
    }
}

/// The space between two fields of a row.
fn spacer() -> UiElement {
    node!(
        Container {
            width: UiUnit::Px(4.0),
            height: UiUnit::Px(1.0),
            ..Default::default()
        },
        flags(ElementFlags::Transparent)
    )
}

/// A line of a selection field, in `color` (else the theme's text), on an
/// item's fill where it is an item.
fn item_row(text: &str, color: Option<RGBA>, item: bool) -> UiElement {
    let mut text = label(text);
    if let Some(color) = color {
        text.color = color;
    }
    node!(
        Container {
            width: UiUnit::FILL,
            height: UiUnit::Fit,
            padding: rect!(3, 5),
            margin: rect!(1, 0),
            color: if item { ITEM } else { RGBA::rgba(0, 0, 0, 0) },
            corner: [UiUnit::Px(CORNER); 4],
            flex_axis: FlexAxis::Horizontal,
            ..Default::default()
        },
        flags(ElementFlags::Transparent),
        node!(
            Container { width: UiUnit::Fill(1.0), height: UiUnit::Fit, ..Default::default() },
            flags(ElementFlags::Transparent),
            node!(text, flags(ElementFlags::Transparent))
        )
    )
}

/// The × that takes an item out of a selection field, reporting `message`.
fn remove_button(message: u16) -> UiElement {
    node!(
        Button { width: UiUnit::Fit, height: UiUnit::Fit, padding: rect!(0, 3), color: RGBA::rgba(0, 0, 0, 0), message, ..Default::default() },
        node!(Text { color: DIM, ..label("×") }, flags(ElementFlags::Transparent))
    )
    .with_tooltip("Take it out", "")
}

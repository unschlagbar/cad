//! Panels of fields that show values of the model: the active body's
//! properties and the last operation's values. A field is named by a
//! [`Field`], which its events carry in their message: a number field shows
//! its value in the display unit, degrees or as a factor, a choice the
//! index of its option, a switch 1 or 0, and a pick field names what an
//! operation takes from the model and, clicked, reports a release.

use iron_oxide::{
    node, rect,
    ui::{
        Button, Container, ElementFlags, FlexAxis, NumberField, Segmented, Text, TextInput, Toggle, Ui, UiElement, UiUnit, Unit,
    },
};

use super::{
    caption, field_frame, gap, label,
    theme::{ACCENT, BORDER, CORNER, DIM, FIELD},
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
    /// What is picked, as text (`FieldPanel::show_pick`); a click picks again.
    Pick,
}

/// Field codes in a message, past a panel's base message.
const CODES: u16 = 32;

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
            Field::Regions | Field::Axis => Control::Pick,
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
                    padding: rect!(5, 6),
                    message,
                    ..Default::default()
                },
                node!(label(""), flags(ElementFlags::Transparent))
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
}

impl FieldPanel {
    pub const fn new(name: &'static str, base: u16) -> Self {
        Self {
            name,
            base,
            fields: Vec::new(),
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

    /// Shows what pick field `field` holds, lit while it picks.
    pub fn show_pick(&self, ui: &mut Ui, field: Field, text: &str, picking: bool) {
        let id = self.fields.iter().find(|&&(f, _)| f == field).map(|&(_, id)| id);
        let Some(mut button) = id.and_then(|id| ui.get_element(id)) else { return };
        let border = if picking { ACCENT } else { BORDER };
        let frame = button.downcast_mut::<Button>(ui);
        let lit = frame.border_color != border;
        frame.border_color = border;
        if lit {
            ui.color_changed();
        }
        if let Some(mut label) = button.child(0)
            && label.downcast_mut::<Text>(ui).set_text(text)
        {
            ui.layout_changed();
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

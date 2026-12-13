//! The toolbar over the viewport's top edge: icon buttons in groups, their
//! set chosen by the app for the mode.

use iron_oxide::{
    node, rect,
    ui::{Absolute, Align, Container, ElementFlags, FlexAxis, Layer, ToolButton, ToolIcon, Ui, UiElement, UiUnit},
};
use iron_oxide::primitives::Vec2;

use super::{TOOLBAR_BUTTONS, VIEWPORT, theme::{BORDER, CORNER, PANEL}};

const TOOLBAR: &str = "toolbar";
/// Physical pixels: `Absolute` places by them.
const MARGIN: f32 = 8.0;
/// Logical pixels.
const GROUP_GAP: f32 = 10.0;
const BUTTON_GAP: f32 = 2.0;

/// One button: its icon, and its name and key for the tooltip.
pub struct ToolbarButton {
    pub icon: ToolIcon,
    pub name: &'static str,
    pub key: String,
}

/// The buttons shown, by index; their events carry `TOOLBAR_BUTTONS` plus it.
#[derive(Default)]
pub struct Toolbar {
    buttons: Vec<usize>,
}

impl Toolbar {
    /// Adds the empty toolbar, floating over the viewport's top edge.
    pub fn create(ui: &mut Ui) {
        let root = node!(
            Absolute {
                align: Align::Top,
                offset: Vec2::new(0.0, MARGIN),
                width: UiUnit::Fit,
                height: UiUnit::Fit,
                color: PANEL,
                border: [1; 4],
                border_color: BORDER,
                corner: [UiUnit::Px(CORNER); 4],
                padding: rect!(3),
                ..Default::default()
            },
            flags(ElementFlags::Transparent),
            node!(
                Container {
                    width: UiUnit::Fit,
                    height: UiUnit::Fit,
                    flex_axis: FlexAxis::Horizontal,
                    ..Default::default()
                },
                name(TOOLBAR),
                flags(ElementFlags::Transparent)
            )
        );
        let root = ui.add_child_to_root(root, Layer::Overlay);
        ui.place_over(root, VIEWPORT);
    }

    /// Replaces the buttons with `groups`, a gap between groups.
    pub fn build(&mut self, ui: &mut Ui, groups: &[Vec<ToolbarButton>]) {
        self.buttons.clear();
        let Some(row) = ui.get_element_by_name(TOOLBAR) else {
            return;
        };
        ui.remove_all_elements(row);
        for (g, group) in groups.iter().enumerate() {
            if g > 0 {
                ui.add_child(space(GROUP_GAP), row);
            }
            for (b, button) in group.iter().enumerate() {
                if b > 0 {
                    ui.add_child(space(BUTTON_GAP), row);
                }
                let message = TOOLBAR_BUTTONS + self.buttons.len() as u16;
                let element = node!(ToolButton::new(button.icon.clone(), message))
                    .with_tooltip(button.name, button.key.clone());
                if let Some(element) = ui.add_child(element, row) {
                    self.buttons.push(element.id());
                }
            }
        }
    }

    /// The index of the button an event's `message` names.
    pub fn button(&self, message: u16) -> Option<usize> {
        let i = message.checked_sub(TOOLBAR_BUTTONS)? as usize;
        (i < self.buttons.len()).then_some(i)
    }

    /// Shows whether button `i`'s tool runs and whether it can act.
    pub fn show_state(&self, ui: &mut Ui, i: usize, active: bool, enabled: bool) {
        if let Some(element) = self.buttons.get(i).and_then(|&id| ui.get_element(id)) {
            ToolButton::set_state(ui, element, active, enabled);
        }
    }
}

fn space(width: f32) -> UiElement {
    node!(
        Container {
            width: UiUnit::Px(width),
            height: UiUnit::Px(1.0),
            ..Default::default()
        },
        flags(ElementFlags::Transparent)
    )
}

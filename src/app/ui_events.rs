//! What the UI reports: its widgets' events (`Ui::pop_event`, drained every
//! wakeup) by their message, the menus' items by their id, and the display
//! settings. Most of them run an `Action`, as a key would.

use iron_oxide::{
    primitives::Vec2,
    ui::{MenuEntry, UiEvent, ValueChange},
};
use winit::{event::MouseButton, event_loop::ActiveEventLoop};

use super::{App, project::Proceed, redraw::RedrawFlags, shortcuts::Action};
use crate::{
    doc::PickMode,
    render::{Display, Unit, ViewPreset},
    ui,
};

impl App {
    /// Widget events from the UI's queue, drained completely.
    pub(super) fn handle_ui_events(&mut self, event_loop: &ActiveEventLoop) {
        while let Some(event) = self.ui.pop_event() {
            let mut display = self.display;
            match (event.message, event.event) {
                (ui::FRAME_ALL, UiEvent::Release(MouseButton::Left)) => self.run(event_loop, Action::FrameAll),
                (ui::MINIMIZE, UiEvent::Release(MouseButton::Left)) => {
                    if let Some(window) = &self.window {
                        window.set_minimized(true);
                    }
                }
                (ui::MAXIMIZE, UiEvent::Release(MouseButton::Left)) => {
                    if let Some(window) = &self.window {
                        window.set_maximized(!window.is_maximized());
                    }
                }
                (ui::CLOSE, UiEvent::Release(MouseButton::Left)) => self.ask_unsaved(event_loop, Proceed::Exit),
                (ui::ANIMATE, UiEvent::Toggle(on)) => display.animate = on,
                (ui::GIZMO, UiEvent::Toggle(on)) => display.gizmo = on,
                (ui::UNITS, UiEvent::Choice(i)) => display.unit = Unit::ALL[i],
                (ui::DECIMALS, UiEvent::Choice(i)) => display.decimals = i,
                (ui::MENU, UiEvent::Menu(id)) => self.menu_chosen(event_loop, id),
                (ui::SEARCH, UiEvent::Choice(row)) => {
                    if let Some(action) = self.searched(row) {
                        self.run(event_loop, action);
                    }
                }
                (message, UiEvent::FileChosen) => {
                    if let Some(file) = self.ui.take_chosen_file() {
                        self.file_chosen(message, file);
                    }
                }
                (message, UiEvent::Release(MouseButton::Left)) if let Some(action) = self.toolbar_action(message) => {
                    self.run(event_loop, action);
                }
                (message, UiEvent::Value(change)) => self.field_changed(message, change),
                (message, UiEvent::Choice(i)) => self.field_changed(message, ValueChange::Commit(i as f64)),
                (message, UiEvent::Release(MouseButton::Left)) if let Some(field) = self.panels.adjust.field(message) => {
                    self.pick_field_clicked(field)
                }
                (message, UiEvent::Release(MouseButton::Left)) if let Some((field, i)) = self.panels.adjust.item(message) => {
                    self.remove_pick_item(field, i)
                }
                (message, UiEvent::Toggle(on)) => self.field_changed(message, ValueChange::Commit(f64::from(u8::from(on)))),
                _ => {}
            }
            self.set_display(display);
        }
    }

    /// An item of one of the app's menus (`open_menu`, `open_pie`).
    fn menu_chosen(&mut self, event_loop: &ActiveEventLoop, id: u16) {
        use ui::menu;
        let action = match id {
            menu::FRAME_ALL => Action::FrameAll,
            menu::ORTHOGRAPHIC => Action::ToggleOrthographic,
            menu::VIEW_TOP => Action::View(ViewPreset::Top),
            menu::VIEW_FRONT => Action::View(ViewPreset::Front),
            menu::VIEW_RIGHT => Action::View(ViewPreset::Right),
            menu::VIEW_ISO => Action::View(ViewPreset::Iso),
            menu::UNDO => Action::Undo,
            menu::REDO => Action::Redo,
            menu::PANEL => Action::TogglePanel,
            menu::SELECT_ALL => Action::SelectAll,
            menu::SELECT_NONE => Action::SelectNone,
            menu::BOX_SELECT => Action::BoxSelect,
            menu::DELETE => Action::DeleteSelected,
            menu::FRAME_SELECTED => Action::FrameSelected,
            menu::IMPORT => Action::Import,
            menu::EXPORT => Action::Export,
            menu::OPEN => Action::Open,
            menu::SAVE => Action::Save,
            menu::SAVE_AS => Action::SaveAs,
            menu::SAVE_CHANGES => Action::Save,
            menu::DISCARD_CHANGES => return self.answer_unsaved(event_loop, true),
            menu::KEEP_CHANGES => return self.answer_unsaved(event_loop, false),
            id if (menu::PICK_MODE..menu::PICK_MODE + PickMode::ALL.len() as u16).contains(&id) => {
                match PickMode::ALL.get((id - menu::PICK_MODE) as usize) {
                    // The menu checks the current mode, and choosing it keeps it.
                    Some(&mode) if mode != self.selection.mode() => Action::PickMode(mode),
                    _ => return,
                }
            }
            menu::HOLE => Action::Hole,
            id if id >= menu::CONSTRAIN => return self.sketch_constrain((id - menu::CONSTRAIN) as usize),
            id => {
                if let Some(&shape) = ui::ADD_SHAPES.get(id.wrapping_sub(menu::ADD) as usize) {
                    self.add_shape(shape);
                }
                return;
            }
        };
        self.run(event_loop, action);
    }

    /// Opens one of the app's menus at the cursor; its items come back in `menu_chosen`.
    pub(super) fn open_menu(&mut self, entries: Vec<MenuEntry>) {
        let at = Vec2::new(self.cursor.x as f32, self.cursor.y as f32);
        self.ui.open_menu(entries, at, ui::MENU);
    }

    /// A pie of `entries` around the cursor, its items chosen as a menu's.
    pub(super) fn open_pie(&mut self, entries: Vec<MenuEntry>) {
        let at = Vec2::new(self.cursor.x as f32, self.cursor.y as f32);
        self.ui.open_pie(entries, at, ui::MENU);
    }

    /// Applies display settings, from the panel or the context menu.
    fn set_display(&mut self, display: Display) {
        if display == self.display {
            return;
        }
        self.display = display;
        ui::show_display(&mut self.ui, &display);
        // The fields show the unit and the decimals.
        self.rebuild_panels();
        if !display.gizmo {
            self.refresh_hover();
        }
        self.redraw.mark(RedrawFlags::OVERLAY);
    }
}

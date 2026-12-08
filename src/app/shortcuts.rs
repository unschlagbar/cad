//! Keyboard shortcuts. A chord's key is what `iron_oxide::ui::shortcut_key`
//! makes of an event: a letter by its label, so `Ctrl+Z` follows the Z on
//! every Latin layout, and any other key by its position. The UI gets every
//! key before any shortcut does.

use winit::keyboard::{KeyCode, ModifiersState};

use crate::render::ViewPreset;

/// Where a binding applies. Lookups go from the most specific active context
/// to `Global`, so a context can shadow a global binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    Global,
    /// While the orbit drag runs.
    Orbit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    ResetView,
    View(ViewPreset),
    ToggleFullscreen,
    TogglePanel,
    CancelModal,
    Undo,
    Redo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub key: KeyCode,
    pub modifiers: ModifiersState,
}

impl Chord {
    pub const fn plain(key: KeyCode) -> Self {
        Self {
            key,
            modifiers: ModifiersState::empty(),
        }
    }
}

struct Binding {
    context: Context,
    chord: Chord,
    action: Action,
}

pub struct Shortcuts {
    bindings: Vec<Binding>,
}

impl Default for Shortcuts {
    fn default() -> Self {
        let mut shortcuts = Self {
            bindings: Vec::new(),
        };
        shortcuts.bind(
            Context::Global,
            Chord::plain(KeyCode::Home),
            Action::ResetView,
        );
        shortcuts.bind(
            Context::Global,
            Chord::plain(KeyCode::F11),
            Action::ToggleFullscreen,
        );
        let ctrl = |key| Chord {
            key,
            modifiers: ModifiersState::CONTROL,
        };
        shortcuts.bind(
            Context::Global,
            Chord::plain(KeyCode::KeyN),
            Action::TogglePanel,
        );
        shortcuts.bind(Context::Global, ctrl(KeyCode::KeyZ), Action::Undo);
        shortcuts.bind(Context::Global, ctrl(KeyCode::KeyY), Action::Redo);
        shortcuts.bind(
            Context::Global,
            Chord {
                key: KeyCode::KeyZ,
                modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT,
            },
            Action::Redo,
        );
        shortcuts.bind(
            Context::Orbit,
            Chord::plain(KeyCode::Escape),
            Action::CancelModal,
        );
        shortcuts
    }
}

impl Shortcuts {
    pub fn bind(&mut self, context: Context, chord: Chord, action: Action) {
        self.bindings.push(Binding {
            context,
            chord,
            action,
        });
    }

    /// `contexts` runs from the most specific to the least.
    pub fn lookup(&self, contexts: &[Context], chord: Chord) -> Option<Action> {
        contexts.iter().find_map(|&context| {
            self.bindings
                .iter()
                .find(|b| b.context == context && b.chord == chord)
                .map(|b| b.action)
        })
    }
}

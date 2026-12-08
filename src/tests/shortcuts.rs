use winit::keyboard::{KeyCode, ModifiersState};

use crate::app::shortcuts::{Action, Chord, Context, Shortcuts};

#[test]
fn specific_context_comes_first() {
    let mut shortcuts = Shortcuts::default();
    let home = Chord::plain(KeyCode::Home);
    shortcuts.bind(Context::Orbit, home, Action::CancelModal);
    assert_eq!(
        shortcuts.lookup(&[Context::Orbit, Context::Global], home),
        Some(Action::CancelModal)
    );
    assert_eq!(
        shortcuts.lookup(&[Context::Global], home),
        Some(Action::ResetView)
    );
}

#[test]
fn modifiers_must_match() {
    let shortcuts = Shortcuts::default();
    let ctrl_home = Chord {
        key: KeyCode::Home,
        modifiers: ModifiersState::CONTROL,
    };
    assert_eq!(shortcuts.lookup(&[Context::Global], ctrl_home), None);
}

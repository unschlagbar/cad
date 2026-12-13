use winit::keyboard::{KeyCode, ModifiersState};

use crate::app::{
    shortcuts::{Action, Chord, Context, Shortcuts},
    sketching::SketchTool,
};

#[test]
fn specific_context_comes_first() {
    let mut shortcuts = Shortcuts::default();
    let home = Chord::plain(KeyCode::Home);
    shortcuts.bind(Context::Camera, home, Action::CancelModal);
    assert_eq!(
        shortcuts.lookup(&[Context::Camera, Context::Global], home),
        Some(Action::CancelModal)
    );
    assert_eq!(
        shortcuts.lookup(&[Context::Global], home),
        Some(Action::FrameAll)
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

#[test]
fn ctrl_numpad_looks_from_the_opposite_side() {
    use crate::render::ViewPreset;
    let shortcuts = Shortcuts::default();
    let ctrl_1 = Chord {
        key: KeyCode::Numpad1,
        modifiers: ModifiersState::CONTROL,
    };
    assert_eq!(
        shortcuts.lookup(&[Context::Global], Chord::plain(KeyCode::Numpad1)),
        Some(Action::View(ViewPreset::Front))
    );
    assert_eq!(
        shortcuts.lookup(&[Context::Global], ctrl_1),
        Some(Action::View(ViewPreset::Back))
    );
}

#[test]
fn selection_keys_apply_only_in_the_scene() {
    use crate::doc::PickMode;
    let shortcuts = Shortcuts::default();
    let two = Chord::plain(KeyCode::Digit2);
    assert_eq!(
        shortcuts.lookup(&[Context::Scene, Context::Global], two),
        Some(Action::PickMode(PickMode::Edges))
    );
    // A camera drag does not see them.
    assert_eq!(
        shortcuts.lookup(&[Context::Camera, Context::Global], two),
        None
    );
    let alt_a = Chord {
        key: KeyCode::KeyA,
        modifiers: ModifiersState::ALT,
    };
    assert_eq!(
        shortcuts.lookup(&[Context::Scene, Context::Global], alt_a),
        Some(Action::SelectNone)
    );
}

#[test]
fn a_transform_shadows_the_global_keys() {
    let shortcuts = Shortcuts::default();
    let transform = [Context::Transform];
    let undo = Chord {
        key: KeyCode::KeyZ,
        modifiers: ModifiersState::CONTROL,
    };
    assert_eq!(shortcuts.lookup(&transform, undo), None);
    assert_eq!(
        shortcuts.lookup(&transform, Chord::plain(KeyCode::KeyZ)),
        Some(Action::Constrain {
            axis: 2,
            plane: false
        })
    );
    let shift_z = Chord {
        key: KeyCode::KeyZ,
        modifiers: ModifiersState::SHIFT,
    };
    assert_eq!(
        shortcuts.lookup(&transform, shift_z),
        Some(Action::Constrain {
            axis: 2,
            plane: true
        })
    );
    assert_eq!(
        shortcuts.lookup(&transform, Chord::plain(KeyCode::Numpad1)),
        None
    );
}

#[test]
fn escape_cancels_the_modal_else_the_background_work() {
    let shortcuts = Shortcuts::default();
    let escape = Chord::plain(KeyCode::Escape);
    assert_eq!(
        shortcuts.lookup(&[Context::Scene, Context::Global], escape),
        Some(Action::CancelWork)
    );
    assert_eq!(
        shortcuts.lookup(&[Context::Transform], escape),
        Some(Action::CancelModal)
    );
}

#[test]
fn ctrl_s_saves_and_with_shift_asks_for_a_file() {
    let shortcuts = Shortcuts::default();
    let s = |modifiers| Chord {
        key: KeyCode::KeyS,
        modifiers,
    };
    let global = [Context::Scene, Context::Global];
    assert_eq!(shortcuts.lookup(&global, s(ModifiersState::CONTROL)), Some(Action::Save));
    assert_eq!(
        shortcuts.lookup(&global, s(ModifiersState::CONTROL | ModifiersState::SHIFT)),
        Some(Action::SaveAs)
    );
    // A transform sees no file keys.
    assert_eq!(shortcuts.lookup(&[Context::Transform], s(ModifiersState::CONTROL)), None);
}

/// Keys are written as a user reads them, from the bindings.
#[test]
fn keys_are_written_out() {
    let shortcuts = Shortcuts::default();
    let sketch = [Context::Sketch, Context::Global];
    let scene = [Context::Scene, Context::Global];
    assert_eq!(shortcuts.key(&sketch, Action::ConstrainMenu), "Shift+C");
    assert_eq!(shortcuts.key(&sketch, Action::SketchTool(SketchTool::Line)), "L");
    assert_eq!(shortcuts.key(&scene, Action::Import), "Ctrl+I");
    assert_eq!(shortcuts.key(&scene, Action::ToggleOrthographic), "Numpad 5");
    assert_eq!(shortcuts.key(&scene, Action::SaveAs), "Ctrl+Shift+S");
    assert_eq!(shortcuts.key(&scene, Action::SketchTool(SketchTool::Line)), "");
    assert_eq!(shortcuts.key(&sketch, Action::Search), "F3");
}

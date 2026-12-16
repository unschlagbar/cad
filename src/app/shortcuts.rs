//! Keyboard shortcuts. A chord's key is what `iron_oxide::ui::shortcut_key`
//! makes of an event: a letter by its label, so `Ctrl+Z` follows the Z on
//! every Latin layout, and any other key by its position. The UI gets every
//! key before any shortcut does.

use winit::keyboard::{KeyCode, ModifiersState};

use super::{sketching::SketchTool, sweep::SweepOp, transform::Tool};
use crate::{
    doc::{Op, PickMode},
    render::ViewPreset,
    sketch::ConstraintKind,
};

/// Where a binding applies. Lookups go from the most specific active context
/// to `Global`, so a context can shadow a global binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    Global,
    /// The viewport while no modal runs: selection.
    Scene,
    /// While a camera drag runs: orbit, pan or zoom.
    Camera,
    BoxSelect,
    /// While `G`, `R` or `S` runs. Digits are typed into its value before
    /// any shortcut sees them.
    Transform,
    /// While the extrude runs, which reads held modifiers as a transform does.
    Extrude,
    /// While a side of an extrude is pushed or pulled; as `Extrude`.
    Pull,
    /// While the revolve runs, or its axis is picked; as `Extrude`.
    Revolve,
    /// While a sketch is edited and no modal runs; it replaces `Scene`.
    Sketch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Frames every body.
    FrameAll,
    View(ViewPreset),
    ToggleOrthographic,
    ToggleFullscreen,
    TogglePanel,
    CancelModal,
    /// Stops the waiting Hole tool, else cancels the background work the
    /// status line shows.
    CancelWork,
    Undo,
    Redo,
    /// Opens the add menu at the cursor.
    AddMenu,
    /// Starts the Hole tool, which waits for a click on a face.
    Hole,
    /// Opens the file dialog for a mesh to import.
    Import,
    /// Opens the file dialog for an STL of the selected bodies, else all.
    Export,
    /// Opens the file dialog for a project to open.
    Open,
    /// Saves the project to its file, or asks for one.
    Save,
    /// Asks for a file to save the project to.
    SaveAs,
    /// Picks in this mode, or back in the mixed one if it is the current.
    PickMode(PickMode),
    SelectAll,
    SelectNone,
    BoxSelect,
    /// Removes the selected bodies.
    DeleteSelected,
    FrameSelected,
    /// Starts a tool on the selected bodies, or switches the running one.
    Transform(Tool),
    /// Copies the selected bodies and moves the copies.
    Duplicate,
    /// Combines the two selected bodies, the active one first.
    Boolean(Op),
    /// Constrains the running tool to an axis (0 to 2), or with `plane` to
    /// the plane without it.
    Constrain {
        axis: usize,
        plane: bool,
    },
    ConfirmModal,
    /// Enters a sketch on the selected flat face (else the XY plane), or
    /// leaves the one being edited.
    ToggleSketch,
    /// Starts a drawing tool, or ends it if it runs.
    SketchTool(SketchTool),
    /// Applies a constraint to the selection if it fits, else starts its
    /// tool, which applies it to what is picked; ends it if it runs.
    ConstraintTool(ConstraintKind),
    /// Ends the running sketch tool, so clicks select.
    SelectTool,
    /// Ends the running curve, the tool, the selection, else the sketch.
    SketchBack,
    /// Dimensions the selected sketch entities and starts typing the value.
    Dimension,
    /// Offers the constraints the selected sketch entities can take.
    ConstrainMenu,
    /// Makes the selected sketch curves construction, or all back.
    Construction,
    /// Takes the last selected sketch curve off an end it shares and hangs
    /// the end on the cursor.
    Detach,
    /// Extrudes the regions selected (or a sketch's only one).
    Extrude,
    /// Revolves the regions selected (or a sketch's only one) around a line.
    Revolve,
    /// The running extrude's or revolve's op.
    SweepOp(SweepOp),
    /// Extrudes the same length to both sides, or back to one.
    ToggleSymmetric,
    /// Runs the extrude through its target, or by its distance again.
    ToggleThrough,
    /// Opens the search over the commands of the mode.
    Search,
}

/// The keys that constrain a transform to X, Y and Z.
pub const AXIS_KEYS: [KeyCode; 3] = [KeyCode::KeyX, KeyCode::KeyY, KeyCode::KeyZ];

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

    /// How the chord is written: `Ctrl+Shift+S`, `Numpad 5`, `Esc`.
    pub fn label(&self) -> String {
        let mut text = String::new();
        let modifiers = [
            (ModifiersState::CONTROL, "Ctrl+"),
            (ModifiersState::SHIFT, "Shift+"),
            (ModifiersState::ALT, "Alt+"),
        ];
        for (modifier, name) in modifiers {
            if self.modifiers.contains(modifier) {
                text.push_str(name);
            }
        }
        let debug = format!("{:?}", self.key);
        let key = match self.key {
            KeyCode::Escape => "Esc",
            KeyCode::Delete => "Del",
            KeyCode::Minus => "-",
            KeyCode::Equal => "=",
            KeyCode::NumpadAdd => "Numpad +",
            KeyCode::NumpadSubtract => "Numpad -",
            KeyCode::NumpadMultiply => "Numpad *",
            KeyCode::NumpadDecimal => "Numpad .",
            KeyCode::NumpadEnter => "Numpad Enter",
            _ => {
                let name = ["Key", "Digit"].iter().find_map(|p| debug.strip_prefix(p));
                match (name, debug.strip_prefix("Numpad")) {
                    (Some(name), _) => name,
                    (None, Some(digit)) => {
                        text.push_str("Numpad ");
                        digit
                    }
                    (None, None) => &debug,
                }
            }
        };
        text.push_str(key);
        text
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
            Action::FrameAll,
        );
        let views = [
            (KeyCode::Numpad1, ViewPreset::Front, ViewPreset::Back),
            (KeyCode::Numpad3, ViewPreset::Right, ViewPreset::Left),
            (KeyCode::Numpad7, ViewPreset::Top, ViewPreset::Bottom),
        ];
        for (key, view, opposite) in views {
            shortcuts.bind(Context::Global, Chord::plain(key), Action::View(view));
            let ctrl = Chord {
                key,
                modifiers: ModifiersState::CONTROL,
            };
            shortcuts.bind(Context::Global, ctrl, Action::View(opposite));
        }
        shortcuts.bind(
            Context::Global,
            Chord::plain(KeyCode::Numpad5),
            Action::ToggleOrthographic,
        );
        shortcuts.bind(
            Context::Global,
            Chord::plain(KeyCode::F11),
            Action::ToggleFullscreen,
        );
        shortcuts.bind(Context::Global, Chord::plain(KeyCode::F3), Action::Search);
        let ctrl = |key| Chord {
            key,
            modifiers: ModifiersState::CONTROL,
        };
        shortcuts.bind(
            Context::Global,
            Chord::plain(KeyCode::KeyN),
            Action::TogglePanel,
        );
        shortcuts.bind(
            Context::Global,
            Chord {
                key: KeyCode::KeyA,
                modifiers: ModifiersState::SHIFT,
            },
            Action::AddMenu,
        );
        shortcuts.bind(Context::Global, ctrl(KeyCode::KeyI), Action::Import);
        shortcuts.bind(Context::Global, ctrl(KeyCode::KeyE), Action::Export);
        shortcuts.bind(Context::Global, ctrl(KeyCode::KeyO), Action::Open);
        shortcuts.bind(Context::Global, ctrl(KeyCode::KeyS), Action::Save);
        let ctrl_shift_s = Chord {
            key: KeyCode::KeyS,
            modifiers: ModifiersState::CONTROL | ModifiersState::SHIFT,
        };
        shortcuts.bind(Context::Global, ctrl_shift_s, Action::SaveAs);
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
        let modes = [
            (KeyCode::Digit1, PickMode::Vertices),
            (KeyCode::Digit2, PickMode::Edges),
            (KeyCode::Digit3, PickMode::Faces),
            (KeyCode::Digit4, PickMode::Bodies),
        ];
        for (key, mode) in modes {
            shortcuts.bind(Context::Scene, Chord::plain(key), Action::PickMode(mode));
        }
        let scene = [
            (Chord::plain(KeyCode::KeyA), Action::SelectAll),
            (
                Chord {
                    key: KeyCode::KeyA,
                    modifiers: ModifiersState::ALT,
                },
                Action::SelectNone,
            ),
            (Chord::plain(KeyCode::KeyB), Action::BoxSelect),
            (Chord::plain(KeyCode::KeyX), Action::DeleteSelected),
            (Chord::plain(KeyCode::Delete), Action::DeleteSelected),
            (Chord::plain(KeyCode::NumpadDecimal), Action::FrameSelected),
            (Chord::plain(KeyCode::Escape), Action::CancelWork),
        ];
        for (chord, action) in scene {
            shortcuts.bind(Context::Scene, chord, action);
        }
        let tools = [
            (KeyCode::KeyG, Tool::Move),
            (KeyCode::KeyR, Tool::Rotate),
            (KeyCode::KeyS, Tool::Scale),
        ];
        for context in [Context::Scene, Context::Sketch] {
            shortcuts.bind(context, Chord::plain(KeyCode::KeyE), Action::Extrude);
            let shift_r = Chord { key: KeyCode::KeyR, modifiers: ModifiersState::SHIFT };
            shortcuts.bind(context, shift_r, Action::Revolve);
        }
        let extrude = [
            (KeyCode::KeyN, Action::SweepOp(SweepOp::New)),
            (KeyCode::KeyJ, Action::SweepOp(SweepOp::Join)),
            (KeyCode::KeyX, Action::SweepOp(SweepOp::Cut)),
            (KeyCode::KeyI, Action::SweepOp(SweepOp::Intersect)),
            (KeyCode::KeyS, Action::ToggleSymmetric),
            (KeyCode::KeyT, Action::ToggleThrough),
            (KeyCode::Enter, Action::ConfirmModal),
            (KeyCode::NumpadEnter, Action::ConfirmModal),
        ];
        for (key, action) in extrude {
            shortcuts.bind(Context::Extrude, Chord::plain(key), action);
            if !matches!(action, Action::ToggleSymmetric | Action::ToggleThrough) {
                shortcuts.bind(Context::Revolve, Chord::plain(key), action);
            }
        }
        for key in [KeyCode::Enter, KeyCode::NumpadEnter] {
            shortcuts.bind(Context::Pull, Chord::plain(key), Action::ConfirmModal);
        }
        for (key, tool) in tools {
            for context in [Context::Scene, Context::Transform] {
                shortcuts.bind(context, Chord::plain(key), Action::Transform(tool));
            }
        }
        shortcuts.bind(
            Context::Scene,
            Chord {
                key: KeyCode::KeyD,
                modifiers: ModifiersState::SHIFT,
            },
            Action::Duplicate,
        );
        let booleans = [
            (KeyCode::NumpadSubtract, Op::Difference),
            (KeyCode::Minus, Op::Difference),
            (KeyCode::NumpadAdd, Op::Union),
            (KeyCode::Equal, Op::Union),
            (KeyCode::NumpadMultiply, Op::Intersection),
        ];
        for (key, op) in booleans {
            shortcuts.bind(Context::Scene, ctrl(key), Action::Boolean(op));
        }
        for (axis, key) in AXIS_KEYS.into_iter().enumerate() {
            let shift = Chord {
                key,
                modifiers: ModifiersState::SHIFT,
            };
            let plain = Action::Constrain { axis, plane: false };
            shortcuts.bind(Context::Transform, Chord::plain(key), plain);
            shortcuts.bind(
                Context::Transform,
                shift,
                Action::Constrain { axis, plane: true },
            );
        }
        for key in [KeyCode::Enter, KeyCode::NumpadEnter] {
            shortcuts.bind(Context::Transform, Chord::plain(key), Action::ConfirmModal);
        }
        for context in [Context::Scene, Context::Sketch] {
            shortcuts.bind(context, Chord::plain(KeyCode::Tab), Action::ToggleSketch);
        }
        let sketch = [
            (KeyCode::KeyL, Action::SketchTool(SketchTool::Line)),
            (KeyCode::KeyC, Action::SketchTool(SketchTool::Circle)),
            (KeyCode::KeyA, Action::SketchTool(SketchTool::Arc)),
            (KeyCode::KeyR, Action::SketchTool(SketchTool::Rectangle)),
            (KeyCode::Escape, Action::SketchBack),
            (KeyCode::KeyD, Action::Dimension),
            (KeyCode::KeyQ, Action::Construction),
            (KeyCode::KeyV, Action::Detach),
            (KeyCode::KeyX, Action::DeleteSelected),
            (KeyCode::Delete, Action::DeleteSelected),
        ];
        for (key, action) in sketch {
            shortcuts.bind(Context::Sketch, Chord::plain(key), action);
        }
        let shift_c = Chord {
            key: KeyCode::KeyC,
            modifiers: ModifiersState::SHIFT,
        };
        shortcuts.bind(Context::Sketch, shift_c, Action::ConstrainMenu);
        for context in [Context::Camera, Context::BoxSelect, Context::Transform, Context::Extrude, Context::Pull, Context::Revolve] {
            shortcuts.bind(context, Chord::plain(KeyCode::Escape), Action::CancelModal);
        }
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

    /// The first key bound to `action` in `contexts`, written out; empty
    /// without one.
    pub fn key(&self, contexts: &[Context], action: Action) -> String {
        contexts
            .iter()
            .find_map(|&context| {
                self.bindings
                    .iter()
                    .find(|b| b.context == context && b.action == action)
            })
            .map_or_else(String::new, |b| b.chord.label())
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

//! The commands: what each `Action` does (`App::run`, the one place keys,
//! toolbar buttons, menus and the search run them), what the UI says about
//! it (its name and icon), the toolbar's buttons for each mode and the
//! command search. Keys come from the bindings (`Shortcuts::key`), so every
//! place that names a command reads it from here.

use std::time::Instant;

use iron_oxide::ui::{ListRow, ToolIcon};
use winit::{event_loop::ActiveEventLoop, window::Fullscreen};

use super::{
    App,
    project::Proceed,
    redraw::RedrawFlags,
    shortcuts::{Action, Context},
    sketching::{self, SketchTool},
    transform::Tool,
    waiting::Waiting,
};
use crate::{
    doc::{Op, PickMode, select_all},
    render::{ViewPreset, constraint_kind_icon},
    sketch::ConstraintKind,
    ui::{self, ToolbarButton, icons},
};

/// The toolbar's groups in the scene.
const SCENE_TOOLBAR: &[&[Action]] = &[
    &[Action::ToggleSketch, Action::Extrude, Action::Revolve],
    &[Action::AddMenu, Action::Hole],
    &[
        Action::Boolean(Op::Difference),
        Action::Boolean(Op::Union),
        Action::Boolean(Op::Intersection),
    ],
    &[Action::Import, Action::Export],
    &[Action::Search],
];

/// The toolbar's groups in sketch mode.
const SKETCH_TOOLBAR: &[&[Action]] = &[
    &[Action::SelectTool],
    &[
        Action::SketchTool(SketchTool::Line),
        Action::SketchTool(SketchTool::Circle),
        Action::SketchTool(SketchTool::Arc),
        Action::SketchTool(SketchTool::Rectangle),
    ],
    &[Action::Dimension, Action::Construction, Action::Detach],
    &[
        Action::ConstraintTool(ConstraintKind::Horizontal),
        Action::ConstraintTool(ConstraintKind::Vertical),
        Action::ConstraintTool(ConstraintKind::Coincident),
        Action::ConstraintTool(ConstraintKind::Parallel),
        Action::ConstraintTool(ConstraintKind::Perpendicular),
        Action::ConstraintTool(ConstraintKind::Tangent),
        Action::ConstraintTool(ConstraintKind::Equal),
        Action::ConstraintTool(ConstraintKind::Concentric),
        Action::ConstraintTool(ConstraintKind::Midpoint),
        Action::ConstraintTool(ConstraintKind::Symmetric),
    ],
    &[Action::Extrude, Action::Revolve, Action::ToggleSketch],
    &[Action::Search],
];

/// What the command search offers in the scene, besides the toolbar.
const SCENE_SEARCH: &[Action] = &[
    Action::Transform(Tool::Move),
    Action::Transform(Tool::Rotate),
    Action::Transform(Tool::Scale),
    Action::Duplicate,
    Action::DeleteSelected,
    Action::SelectAll,
    Action::SelectNone,
    Action::BoxSelect,
    Action::PickMode(PickMode::Vertices),
    Action::PickMode(PickMode::Edges),
    Action::PickMode(PickMode::Faces),
    Action::PickMode(PickMode::Bodies),
    Action::FrameSelected,
];

/// What the command search offers in sketch mode, besides the toolbar.
const SKETCH_SEARCH: &[Action] = &[Action::ConstrainMenu, Action::DeleteSelected];

/// What the command search offers in every mode.
const GLOBAL_SEARCH: &[Action] = &[
    Action::Undo,
    Action::Redo,
    Action::FrameAll,
    Action::View(ViewPreset::Top),
    Action::View(ViewPreset::Front),
    Action::View(ViewPreset::Right),
    Action::View(ViewPreset::Bottom),
    Action::View(ViewPreset::Back),
    Action::View(ViewPreset::Left),
    Action::View(ViewPreset::Iso),
    Action::ToggleOrthographic,
    Action::TogglePanel,
    Action::ToggleFullscreen,
    Action::Open,
    Action::Save,
    Action::SaveAs,
];

/// Every command the search offers in the mode: the toolbar's, then the
/// mode's others, then those of every mode.
pub fn searchable(sketching: bool) -> Vec<Action> {
    let (groups, _) = toolbar(sketching);
    let others = if sketching { SKETCH_SEARCH } else { SCENE_SEARCH };
    let mut actions: Vec<Action> = groups.iter().flat_map(|group| group.iter()).copied().collect();
    actions.retain(|&action| action != Action::Search);
    for &action in others.iter().chain(GLOBAL_SEARCH) {
        if !actions.contains(&action) {
            actions.push(action);
        }
    }
    actions
}

/// The toolbar's groups and the shortcut contexts of the mode.
pub fn toolbar(sketching: bool) -> (&'static [&'static [Action]], &'static [Context]) {
    match sketching {
        true => (SKETCH_TOOLBAR, &[Context::Sketch, Context::Global]),
        false => (SCENE_TOOLBAR, &[Context::Scene, Context::Global]),
    }
}

/// The toolbar's buttons for `actions`, with the keys `key` gives.
pub fn toolbar_buttons(
    groups: &[&[Action]],
    sketching: bool,
    key: impl Fn(Action) -> String,
) -> Vec<Vec<ToolbarButton>> {
    groups
        .iter()
        .map(|group| {
            group
                .iter()
                .map(|&action| ToolbarButton {
                    icon: icon(action, sketching).expect("a toolbar action has an icon"),
                    name: name(action, sketching),
                    key: key(action),
                })
                .collect()
        })
        .collect()
}

/// What `action` is called; `sketching` names the sketch toggle for what it does.
pub fn name(action: Action, sketching: bool) -> &'static str {
    match action {
        Action::FrameAll => "Frame all",
        Action::View(view) => match view {
            ViewPreset::Top => "Top view",
            ViewPreset::Bottom => "Bottom view",
            ViewPreset::Front => "Front view",
            ViewPreset::Back => "Back view",
            ViewPreset::Right => "Right view",
            ViewPreset::Left => "Left view",
            ViewPreset::Iso => "Isometric view",
        },
        Action::ToggleOrthographic => "Orthographic",
        Action::ToggleFullscreen => "Full screen",
        Action::TogglePanel => "Side panel",
        Action::CancelModal => "Cancel",
        Action::CancelWork => "Cancel work",
        Action::Undo => "Undo",
        Action::Redo => "Redo",
        Action::AddMenu => "Add",
        Action::Hole => "Hole",
        Action::Import => "Import",
        Action::Export => "Export STL",
        Action::Open => "Open",
        Action::Save => "Save",
        Action::SaveAs => "Save as",
        Action::PickMode(mode) => match mode {
            PickMode::Mixed => "Pick anything",
            PickMode::Vertices => "Pick vertices",
            PickMode::Edges => "Pick edges",
            PickMode::Faces => "Pick faces",
            PickMode::Bodies => "Pick bodies",
        },
        Action::SelectAll => "Select all",
        Action::SelectNone => "Select none",
        Action::BoxSelect => "Box select",
        Action::DeleteSelected => "Delete",
        Action::FrameSelected => "Frame selection",
        Action::Transform(tool) => match tool {
            Tool::Move => "Move",
            Tool::Rotate => "Rotate",
            Tool::Scale => "Scale",
        },
        Action::Duplicate => "Duplicate",
        Action::Boolean(op) => match op {
            Op::Difference => "Difference",
            Op::Union => "Union",
            Op::Intersection => "Intersection",
        },
        Action::Constrain { .. } => "Constrain to an axis",
        Action::ConfirmModal => "Confirm",
        Action::ToggleSketch if sketching => "Finish sketch",
        Action::ToggleSketch => "Sketch",
        Action::SketchTool(tool) => match tool {
            SketchTool::Line => "Line",
            SketchTool::Circle => "Circle",
            SketchTool::Arc => "Arc",
            SketchTool::Rectangle => "Rectangle",
        },
        Action::ConstraintTool(kind) => kind.name(),
        Action::SelectTool => "Select",
        Action::SketchBack => "Back",
        Action::Dimension => "Dimension",
        Action::ConstrainMenu => "Constrain",
        Action::Construction => "Construction",
        Action::Detach => "Detach",
        Action::Extrude => "Extrude",
        Action::Revolve => "Revolve",
        Action::SweepOp(op) => op.name(),
        Action::ToggleSymmetric => "Symmetric",
        Action::ToggleThrough => "Through",
        Action::Search => "Search commands",
    }
}

/// The icon of `action`, where it has one.
pub fn icon(action: Action, sketching: bool) -> Option<ToolIcon> {
    match action {
        Action::ConstraintTool(kind) => return Some(ToolIcon::Lines(constraint_kind_icon(kind))),
        Action::Extrude => return Some(ToolIcon::Lines(icons::EXTRUDE)),
        Action::Revolve => return Some(ToolIcon::Lines(icons::REVOLVE)),
        Action::Construction => return Some(ToolIcon::Lines(icons::CONSTRUCTION)),
        Action::Detach => return Some(ToolIcon::Lines(icons::DETACH)),
        _ => {}
    }
    Some(ToolIcon::Glyph(match action {
        Action::FrameAll => icons::HOUSE,
        Action::Undo => icons::UNDO,
        Action::Redo => icons::REDO,
        Action::AddMenu => icons::BOX,
        Action::Hole => icons::HOLE,
        Action::Import => icons::IMPORT,
        Action::Export => icons::EXPORT,
        Action::Boolean(Op::Difference) => icons::DIFFERENCE,
        Action::Boolean(Op::Union) => icons::UNION,
        Action::Boolean(Op::Intersection) => icons::INTERSECTION,
        Action::ToggleSketch if sketching => icons::FINISH,
        Action::ToggleSketch => icons::SKETCH,
        Action::SketchTool(SketchTool::Line) => icons::LINE,
        Action::SketchTool(SketchTool::Circle) => icons::CIRCLE,
        Action::SketchTool(SketchTool::Arc) => icons::ARC,
        Action::SketchTool(SketchTool::Rectangle) => icons::RECTANGLE,
        Action::Dimension => icons::DIMENSION,
        Action::ConstrainMenu => icons::CONSTRAIN,
        Action::SelectTool => icons::SELECT,
        Action::Search => icons::SEARCH,
        _ => return None,
    }))
}

/// The toolbar and the search, as last built.
#[derive(Default)]
pub(super) struct CommandBar {
    pub toolbar: ui::Toolbar,
    /// Whether the toolbar holds sketch mode's buttons; `None` before it was built.
    built_for: Option<bool>,
    /// The commands the open search lists, by row.
    searched: Vec<Action>,
}

impl App {
    /// Runs `action`, whichever key, button, menu item or search row asked for it.
    pub(super) fn run(&mut self, event_loop: &ActiveEventLoop, action: Action) {
        match action {
            Action::FrameAll => self.frame_view(self.doc.framed()),
            Action::FrameSelected => {
                if let Some(sphere) = self.selection.bounds(&self.doc, &self.derived) {
                    self.frame_view(sphere);
                }
            }
            Action::View(view) => self.look(view),
            Action::ToggleOrthographic => {
                self.view.stop();
                self.view.camera.orthographic = !self.view.camera.orthographic;
                // A projection chosen now is the one to come back to.
                self.view.chosen_orthographic = None;
                self.redraw.mark(RedrawFlags::CAMERA);
            }
            Action::ToggleFullscreen => {
                if let Some(window) = &self.window {
                    let fullscreen = match window.fullscreen() {
                        Some(_) => None,
                        None => Some(Fullscreen::Borderless(None)),
                    };
                    window.set_fullscreen(fullscreen);
                }
            }
            Action::TogglePanel => ui::toggle_panel(&mut self.ui),
            Action::Search => self.open_search(),
            Action::AddMenu => self.open_menu(ui::add_menu()),

            Action::Undo => self.step_history(true),
            Action::Redo => self.step_history(false),
            Action::CancelWork if self.waiting.is_some() => self.stop_waiting(),
            Action::CancelWork => self.cancel_work(Instant::now()),

            Action::Import => self.ask_import(),
            Action::Export => self.ask_export(),
            Action::Open => self.ask_unsaved(event_loop, Proceed::Open),
            Action::Save => self.save_project(),
            Action::SaveAs => self.ask_save_as(),

            Action::PickMode(mode) => {
                let mode = if self.selection.mode() == mode { PickMode::Mixed } else { mode };
                self.selection.set_mode(mode);
                // The highlight and the pick both follow the mode.
                self.redraw.mark(RedrawFlags::SELECTION);
                self.refresh_hover();
            }
            Action::SelectAll => {
                if self.selection.replace(select_all(&self.doc, &self.derived, self.selection.mode())) {
                    self.redraw.mark(RedrawFlags::SELECTION);
                }
            }
            Action::SelectNone => {
                if self.selection.clear() {
                    self.redraw.mark(RedrawFlags::SELECTION);
                }
            }
            Action::BoxSelect => self.start_box_select(),

            Action::DeleteSelected if self.sketching.is_some() => self.sketch_delete(),
            Action::DeleteSelected => self.delete_selected(),
            Action::Duplicate => self.duplicate(event_loop),
            Action::Boolean(op) => self.combine(op),
            Action::Hole => self.toggle_hole(),

            Action::Transform(tool) => self.transform_key(event_loop, tool),
            Action::Constrain { axis, plane } => self.constrain_transform(axis, plane),
            Action::ConfirmModal => self.end_modal(event_loop, false),
            Action::CancelModal => self.end_modal(event_loop, true),

            Action::ToggleSketch => self.toggle_sketch(),
            Action::SketchTool(tool) => self.sketch_tool(Some(tool)),
            Action::SelectTool => self.sketch_tool(None),
            Action::ConstraintTool(kind) => self.sketch_constraint_tool(kind),
            Action::SketchBack => self.sketch_back(),
            Action::Dimension => self.sketch_dimension(),
            Action::ConstrainMenu => self.sketch_constrain_menu(),
            Action::Construction => self.sketch_construction(),
            Action::Detach => self.sketch_detach(),

            Action::Extrude => self.start_extrude(event_loop),
            Action::Revolve => self.start_revolve(event_loop),
            Action::SweepOp(op) => self.sweep_op(op),
            Action::ToggleSymmetric => self.toggle_symmetric(),
            Action::ToggleThrough => self.toggle_through(),
        }
    }

    /// Builds the toolbar for the mode when the mode changed, and shows
    /// which tool runs and which buttons can act.
    pub(super) fn refresh_toolbar(&mut self) {
        let sketching = self.sketching.is_some();
        let (groups, contexts) = toolbar(sketching);
        if self.commands.built_for != Some(sketching) {
            let buttons = toolbar_buttons(groups, sketching, |action| self.shortcuts.key(contexts, action));
            self.commands.toolbar.build(&mut self.ui, &buttons);
            self.commands.built_for = Some(sketching);
        }
        let running = self.sketching.as_ref().map(|mode| mode.tool);
        let tool_running = |tool| running == Some(tool);
        for (i, &action) in groups.iter().flat_map(|group| group.iter()).enumerate() {
            let active = match action {
                Action::SketchTool(tool) => tool_running(Some(sketching::Tool::Draw(tool))),
                Action::ConstraintTool(kind) => tool_running(Some(sketching::Tool::Constrain(kind))),
                Action::SelectTool => tool_running(None),
                Action::Hole => matches!(self.waiting, Some(Waiting::Hole)),
                _ => false,
            };
            let enabled = self.can_run(action);
            self.commands.toolbar.show_state(&mut self.ui, i, active, enabled);
        }
    }

    /// Opens the search over the commands that can run now, each with its key.
    pub(super) fn open_search(&mut self) {
        let sketching = self.sketching.is_some();
        let (_, contexts) = toolbar(sketching);
        let mut actions = searchable(sketching);
        actions.retain(|&action| self.can_run(action));
        let rows = actions
            .iter()
            .map(|&action| ListRow {
                label: name(action, sketching).into(),
                detail: self.shortcuts.key(contexts, action),
                ..Default::default()
            })
            .collect();
        self.commands.searched = actions;
        self.ui.open_search("Commands", rows, ui::SEARCH);
    }

    /// The command the search chose, by its row.
    pub(super) fn searched(&mut self, row: usize) -> Option<Action> {
        self.commands.searched.get(row).copied()
    }

    /// The action of the toolbar button an event's `message` names.
    pub(super) fn toolbar_action(&self, message: u16) -> Option<Action> {
        let i = self.commands.toolbar.button(message)?;
        let (groups, _) = toolbar(self.commands.built_for?);
        groups.iter().flat_map(|group| group.iter()).nth(i).copied()
    }

    /// Whether `action` would do anything now; a toolbar button that would
    /// not is dimmed.
    fn can_run(&self, action: Action) -> bool {
        let sketch_selection = self.sketching.as_ref().map(|mode| !mode.selected.is_empty());
        match action {
            Action::Boolean(_) => self.selection.bodies().len() == 2,
            Action::Dimension | Action::ConstrainMenu | Action::Construction => sketch_selection == Some(true),
            Action::Detach => self.sketching.as_ref().is_some_and(|mode| mode.can_detach()),
            Action::DeleteSelected => sketch_selection.unwrap_or(!self.selection.is_empty()),
            Action::Transform(_) | Action::Duplicate | Action::FrameSelected | Action::SelectNone => {
                !self.selection.is_empty()
            }
            Action::Export | Action::FrameAll => self.doc.tops().next().is_some(),
            Action::Extrude | Action::Revolve => self.can_sweep(),
            Action::Undo => self.doc.can_undo(),
            Action::Redo => self.doc.can_redo(),
            _ => true,
        }
    }
}

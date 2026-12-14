//! The project and its files: opening, saving and asking about unsaved
//! changes, importing and exporting, and the title that names the file.
//! Files are read and written on threads (`Files`); their results arrive
//! as `AppEvent::FilesReady` and are taken in `files_ready`.

use std::path::{Path, PathBuf};

use iron_oxide::{primitives::Vec2, ui::FileRequest};
use winit::event_loop::ActiveEventLoop;

use super::{
    App,
    files::{self, Files},
    redraw::RedrawFlags,
};
use crate::{
    doc::{BodyId, Selected, Source},
    io::{self, project},
    ui,
};

/// The project file and its files' work.
pub(super) struct Project {
    pub files: Files,
    /// Results of `files` are ready; they are taken once no preview runs,
    /// so a commit never folds into one.
    pub results_waiting: bool,
    /// The project file the document was opened from or saved to.
    path: Option<PathBuf>,
    /// What waits for unsaved changes to be saved or discarded.
    proceed: Option<Proceed>,
    /// Whether the title shows unsaved changes.
    title_modified: bool,
}

/// What can wait for unsaved changes.
pub(super) enum Proceed {
    Exit,
    /// The file dialog for a project to open.
    Open,
    OpenFile(PathBuf),
}

impl Project {
    pub fn new(files: Files) -> Self {
        Self { files, results_waiting: false, path: None, proceed: None, title_modified: false }
    }
}

impl App {
    /// Goes on with `then` once the document has no unsaved changes, else
    /// asks whether to save them first.
    pub(super) fn ask_unsaved(&mut self, event_loop: &ActiveEventLoop, then: Proceed) {
        if !self.doc.modified() {
            return self.go_on(event_loop, then);
        }
        self.project.proceed = Some(then);
        let name = self.project.path.as_deref().and_then(Path::file_name);
        let name = name.map_or("The model".into(), |name| name.to_string_lossy());
        let center = Vec2::new(self.size.width as f32 / 2.0, self.size.height as f32 / 2.0);
        self.ui.open_menu(ui::unsaved_menu(&name), center, ui::MENU);
    }

    /// The unsaved changes menu's answer: discard them and go on, or keep them.
    pub(super) fn answer_unsaved(&mut self, event_loop: &ActiveEventLoop, discard: bool) {
        if let Some(then) = self.project.proceed.take()
            && discard
        {
            self.go_on(event_loop, then);
        }
    }

    fn go_on(&mut self, event_loop: &ActiveEventLoop, then: Proceed) {
        match then {
            Proceed::Exit => event_loop.exit(),
            Proceed::Open => self.open_file_dialog("Open a project", &[project::EXTENSION], String::new(), false, ui::OPEN),
            Proceed::OpenFile(path) => self.project.files.open(path),
        }
    }

    /// Opens the file dialog in the folder of the last file, its choice
    /// arriving as `UiEvent::FileChosen` with `message`.
    fn open_file_dialog(&mut self, title: &str, extensions: &'static [&'static str], name: String, save: bool, message: u16) {
        let request = FileRequest {
            title: title.into(),
            directory: self.project.files.folder().to_owned(),
            extensions,
            name,
            save,
        };
        self.ui.open_file_dialog(request, message);
    }

    pub(super) fn ask_import(&mut self) {
        self.open_file_dialog("Import a mesh", &io::EXTENSIONS, String::new(), false, ui::IMPORT);
    }

    /// Asks where to export the bodies an export takes, named after the first.
    pub(super) fn ask_export(&mut self) {
        let Some(&first) = self.export_ids().first() else {
            self.notice = Some("Nothing to export".into());
            return;
        };
        let name = self.export_name(first);
        self.open_file_dialog("Export as STL", &["stl"], name, true, ui::EXPORT);
    }

    /// Saves to the project's file, else asks for one like `ask_save_as`.
    pub(super) fn save_project(&mut self) {
        match self.project.path.clone() {
            Some(path) => self.save(path),
            None => self.ask_save_as(),
        }
    }

    pub(super) fn ask_save_as(&mut self) {
        let name = self.project.path.as_deref().and_then(Path::file_name);
        let name = name.map_or(format!("model.{}", project::EXTENSION), |n| n.to_string_lossy().into_owned());
        self.open_file_dialog("Save the project", &[project::EXTENSION], name, true, ui::SAVE);
    }

    /// The file dialog chose `file` for what `message` asked.
    pub(super) fn file_chosen(&mut self, message: u16, file: PathBuf) {
        match message {
            ui::IMPORT => self.project.files.import(file),
            ui::EXPORT => self.export(file),
            ui::OPEN => self.project.files.open(file),
            ui::SAVE => self.save(file),
            _ => {}
        }
    }

    /// A file dropped on the window: a project opens, anything else is imported.
    pub(super) fn dropped(&mut self, event_loop: &ActiveEventLoop, path: PathBuf) {
        match project::is_project(&path) {
            true => self.ask_unsaved(event_loop, Proceed::OpenFile(path)),
            false => self.project.files.import(path),
        }
    }

    /// Saves the document as a project to `file` on a thread.
    fn save(&mut self, file: PathBuf) {
        let features = self.doc.features().to_vec();
        self.project.files.save(file, self.doc.mark(), self.doc.tolerance(), features, self.doc.rollback());
    }

    /// The top bodies an export takes: the selected ones, else all.
    fn export_ids(&self) -> Vec<BodyId> {
        match self.selection.bodies() {
            selected if !selected.is_empty() => selected,
            _ => self.doc.tops().map(|body| body.id).collect(),
        }
    }

    /// The file name an export of `body` starts with: the name of the file
    /// its first solid was imported from, else its own name.
    fn export_name(&self, body: BodyId) -> String {
        let solid = self.doc.solids(body).first().and_then(|&id| self.doc.solid(id));
        let name = match solid.map(|solid| &solid.source) {
            Some(Source::Import(import)) => &import.name,
            _ => self.doc.body(body).map_or("model", |body| body.name()),
        };
        let stem = Path::new(name).file_stem().map_or(name.into(), |stem| stem.to_string_lossy());
        format!("{stem}.stl")
    }

    /// Writes the bodies an export takes to `file` on a thread, or says why not.
    fn export(&mut self, file: PathBuf) {
        match files::export_bodies(&self.doc, &self.derived, &self.export_ids()) {
            Ok(bodies) => self.project.files.export(file, bodies),
            Err(reason) => self.notice = Some(reason),
        }
    }

    /// The project file the document belongs to, shown in the title.
    fn set_project(&mut self, path: Option<PathBuf>) {
        self.project.path = path;
        self.show_title();
    }

    /// The project's name in the title, marked while it has unsaved changes.
    fn show_title(&mut self) {
        self.project.title_modified = self.doc.modified();
        let name = self.project.path.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy());
        let mark = if self.project.title_modified { "*" } else { "" };
        let title = name.map_or(format!("CAD{mark}"), |name| format!("{name}{mark} - CAD"));
        ui::show_title(&mut self.ui, &title);
        if let Some(window) = &self.window {
            window.set_title(&title);
        }
    }

    /// Once per wakeup: takes the files that are done, once no preview
    /// runs; drops what waited for a save that nothing asks or saves any
    /// more; and keeps the title's unsaved mark up to date.
    pub(super) fn follow_project(&mut self, event_loop: &ActiveEventLoop) {
        if self.project.results_waiting && !self.doc.previewing() {
            self.project.results_waiting = false;
            self.files_ready(event_loop);
        }
        // Its menu or dialog was closed without an answer.
        if self.project.proceed.is_some() && !self.ui.menu_open() && !self.ui.dialog_open() && !self.project.files.saving() {
            self.project.proceed = None;
        }
        if self.doc.modified() != self.project.title_modified {
            self.show_title();
        }
    }

    /// Takes the files that are done: an opened project replaces the
    /// document, an import adds its body as its own step, selected and
    /// framed, and the status line says what each found.
    fn files_ready(&mut self, event_loop: &ActiveEventLoop) {
        for saved in self.project.files.saved() {
            self.notice = Some(match saved.result {
                Ok((path, mark)) => {
                    self.doc.saved_at(mark);
                    self.set_project(Some(path));
                    if let Some(then) = self.project.proceed.take() {
                        self.go_on(event_loop, then);
                    }
                    format!("Saved {}", saved.name)
                }
                Err(reason) => {
                    self.project.proceed = None;
                    format!("{} was not saved: {reason}", saved.name)
                }
            });
        }
        for opened in self.project.files.opened() {
            match opened.result {
                Ok((path, doc)) => {
                    self.replace_document(doc);
                    self.set_project(Some(path));
                    self.notice = Some(format!("Opened {}", opened.name));
                }
                Err(reason) => self.notice = Some(format!("{} could not be opened: {reason}", opened.name)),
            }
        }
        for exported in self.project.files.exported() {
            self.notice = Some(files::export_summary(&exported));
        }
        for imported in self.project.files.imported() {
            let summary = files::import_summary(&imported);
            if let Ok((mesh, report)) = imported.result {
                let feature = self.doc.new_import(imported.name, mesh, report);
                let id = feature.id.body();
                if self.commit(self.doc.adding(vec![feature])) {
                    self.selection.replace([Selected::Body(id)]);
                    self.redraw.mark(RedrawFlags::SELECTION);
                    if let Some(sphere) = self.doc.bounding_sphere(id) {
                        self.frame_view(sphere);
                    }
                }
            }
            self.notice = Some(summary);
        }
    }
}

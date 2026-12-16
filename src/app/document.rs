//! Changes to the document and what follows them: every commit, undo,
//! redo and preview goes through here, so the history, the scene, the
//! selection and the derived meshes all see it. Background computations
//! report back here too.

use std::time::Instant;

use super::{App, redraw::RedrawFlags, status};
use crate::doc::{Command, Document, Mark};

impl App {
    /// Applies `command` as one undo step; returns whether it recorded one.
    /// The last operation is no longer the last.
    pub(crate) fn commit(&mut self, command: Command) -> bool {
        self.set_last_op(None);
        let before = self.doc.mark();
        let recorded = self.doc.commit(command);
        self.document_changed(before);
        recorded
    }

    /// Undoes or redoes one step.
    pub(super) fn step_history(&mut self, undo: bool) {
        let before = self.doc.mark();
        let done = match undo {
            true => self.doc.undo(),
            false => self.doc.redo(),
        };
        if done {
            self.set_last_op(None);
            self.document_changed(before);
        }
    }

    /// The document changed: its history and the scene show it, and what
    /// went drops out of the selection.
    pub(super) fn document_changed(&mut self, before: Mark) {
        self.notice = None;
        if let Some(mode) = &mut self.sketching
            && !mode.refresh(&self.doc)
        {
            self.leave_sketch();
        }
        self.refresh_sketch_snaps();
        crate::ui::show_history(&mut self.ui, &self.doc);
        self.update_derived(before);
        self.show_features();
        if self.selection.retain(&self.doc, &self.derived) {
            self.redraw.mark(RedrawFlags::SELECTION);
        }
        self.redraw.mark(RedrawFlags::GEOMETRY | RedrawFlags::TRANSFORMS | RedrawFlags::OVERLAY);
    }

    /// A preview or an amend changed the document from `before`: the scene
    /// shows it.
    pub(super) fn document_previewed(&mut self, before: Mark) {
        self.update_derived(before);
        self.show_features();
        self.redraw.mark(RedrawFlags::GEOMETRY | RedrawFlags::TRANSFORMS | RedrawFlags::OVERLAY);
    }

    /// Makes `doc` the document, with nothing selected, and frames it. The
    /// old document's derived meshes are forgotten, because its body ids
    /// may name other recipes in the new one.
    pub(super) fn replace_document(&mut self, doc: Document) {
        self.doc = doc;
        self.derived.reset();
        self.selection.clear();
        self.hover = Default::default();
        self.hover.stale = true;
        self.computing_from = None;
        self.set_last_op(None);
        self.document_changed(self.doc.mark());
        self.redraw.mark(RedrawFlags::SELECTION);
        self.frame_view(self.doc.framed());
    }

    /// Asks for the derived meshes the document needs after a change from
    /// `before`; returns whether a shown mesh changed at once.
    pub(super) fn update_derived(&mut self, before: Mark) -> bool {
        let computing = self.derived.running_since().is_some();
        let changed = self.derived.update(&self.doc);
        if self.derived.running_since().is_none() {
            self.computing_from = None;
        } else if !computing {
            self.computing_from = Some(before);
        }
        changed
    }

    /// `AppEvent::GeometryReady`: takes the derived meshes that are ready;
    /// the scene and the selection follow them.
    pub(super) fn geometry_ready(&mut self) {
        if !self.derived.receive() {
            return;
        }
        if self.derived.running_since().is_none() {
            self.computing_from = None;
        }
        self.selection.retain(&self.doc, &self.derived);
        self.refresh_sketch_snaps();
        self.show_features();
        self.redraw.mark(RedrawFlags::GEOMETRY | RedrawFlags::SELECTION | RedrawFlags::OVERLAY);
    }

    /// Cancels the background work the status line shows: files are
    /// dropped, and a computation goes with the change that started it.
    pub(super) fn cancel_work(&mut self, now: Instant) {
        let mut notice = Vec::new();
        if self.project.files.running().is_some_and(|(.., since)| status::mentioned(since, now)) {
            let n = self.project.files.cancel();
            notice.push(if n == 1 { "File cancelled".to_string() } else { format!("{n} files cancelled") });
        }
        if self.derived.running_since().is_some_and(|since| status::mentioned(since, now))
            && let Some(mark) = self.computing_from.take()
        {
            let before = self.doc.mark();
            if self.doc.restore(mark) {
                self.set_last_op(None);
                self.document_changed(before);
                notice.push("Computation cancelled, its step undone (Ctrl+Y redoes it)".to_string());
            }
        }
        if !notice.is_empty() {
            self.notice = Some(notice.join("; "));
        }
    }
}

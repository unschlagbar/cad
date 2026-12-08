//! The document: what the user builds. It changes only through [`Command`]s,
//! and every committed command is one undo step.

/// A change to the document. Applying one returns its inverse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    SetCubeEdge(f64),
}

pub struct Document {
    /// Edge length of the cube, in model units.
    cube_edge: f64,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The inverse of the first preview since the last commit or cancel: it
    /// restores the state from before the preview began. Previews between two
    /// commits change one value, so later inverses are not needed.
    preview: Option<Command>,
}

#[derive(Clone, Copy)]
struct Step {
    forward: Command,
    inverse: Command,
}

impl Document {
    pub fn cube_edge(&self) -> f64 {
        self.cube_edge
    }

    /// Applies `command` without recording it: a live preview, followed by
    /// [`Document::commit`] or [`Document::cancel`].
    pub fn preview(&mut self, command: Command) {
        let inverse = self.apply(command);
        self.preview.get_or_insert(inverse);
    }

    /// Applies `command` and records it as one undo step, together with the
    /// preview before it, if any. A command that changes nothing records nothing.
    pub fn commit(&mut self, command: Command) {
        let inverse = self.apply(command);
        let inverse = self.preview.take().unwrap_or(inverse);
        if inverse != command {
            self.undo.push(Step {
                forward: command,
                inverse,
            });
            self.redo.clear();
        }
    }

    /// Undoes the running preview. Returns whether there was one.
    pub fn cancel(&mut self) -> bool {
        let Some(inverse) = self.preview.take() else {
            return false;
        };
        self.apply(inverse);
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Every recorded command in the order it was first made, each with
    /// whether it is done; the undone ones come last and can be redone.
    pub fn history(&self) -> impl Iterator<Item = (Command, bool)> {
        let done = self.undo.iter().map(|step| (step.forward, true));
        done.chain(self.redo.iter().rev().map(|step| (step.forward, false)))
    }

    /// Returns whether there was a step to undo.
    pub fn undo(&mut self) -> bool {
        self.cancel();
        let Some(step) = self.undo.pop() else {
            return false;
        };
        self.apply(step.inverse);
        self.redo.push(step);
        true
    }

    /// Returns whether there was a step to redo.
    pub fn redo(&mut self) -> bool {
        self.cancel();
        let Some(step) = self.redo.pop() else {
            return false;
        };
        self.apply(step.forward);
        self.undo.push(step);
        true
    }

    fn apply(&mut self, command: Command) -> Command {
        match command {
            Command::SetCubeEdge(edge) => {
                Command::SetCubeEdge(std::mem::replace(&mut self.cube_edge, edge))
            }
        }
    }
}

impl Default for Document {
    fn default() -> Self {
        Self {
            cube_edge: 2.0,
            undo: Vec::new(),
            redo: Vec::new(),
            preview: None,
        }
    }
}

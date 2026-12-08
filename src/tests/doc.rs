use crate::doc::{Command, Document};

#[test]
fn previews_and_commit_are_one_undo_step() {
    let mut doc = Document::default();
    let start = doc.cube_edge();
    for value in [2.5, 3.0, 3.5] {
        doc.preview(Command::SetCubeEdge(value));
    }
    doc.commit(Command::SetCubeEdge(4.0));
    assert_eq!(doc.cube_edge(), 4.0);

    assert!(doc.undo());
    assert_eq!(doc.cube_edge(), start);
    assert!(!doc.undo());

    assert!(doc.redo());
    assert_eq!(doc.cube_edge(), 4.0);
}

#[test]
fn history_lists_done_then_undone_steps() {
    let mut doc = Document::default();
    for value in [3.0, 4.0, 5.0] {
        doc.commit(Command::SetCubeEdge(value));
    }
    doc.undo();
    doc.undo();
    let history: Vec<_> = doc.history().collect();
    assert_eq!(
        history,
        [
            (Command::SetCubeEdge(3.0), true),
            (Command::SetCubeEdge(4.0), false),
            (Command::SetCubeEdge(5.0), false),
        ]
    );
}

#[test]
fn cancel_restores_the_value_before_the_preview() {
    let mut doc = Document::default();
    let start = doc.cube_edge();
    doc.preview(Command::SetCubeEdge(7.0));
    doc.preview(Command::SetCubeEdge(8.0));
    assert!(doc.cancel());
    assert_eq!(doc.cube_edge(), start);
    assert!(!doc.undo());
}

#[test]
fn unchanged_commit_records_nothing() {
    let mut doc = Document::default();
    let start = doc.cube_edge();
    doc.preview(Command::SetCubeEdge(5.0));
    doc.commit(Command::SetCubeEdge(start));
    assert!(!doc.undo());
}

#[test]
fn a_new_step_clears_redo() {
    let mut doc = Document::default();
    doc.commit(Command::SetCubeEdge(3.0));
    doc.undo();
    doc.commit(Command::SetCubeEdge(4.0));
    assert!(!doc.redo());
}

#[test]
fn can_undo_and_redo_follow_the_history() {
    let mut doc = Document::default();
    assert!(!doc.can_undo() && !doc.can_redo());
    doc.commit(Command::SetCubeEdge(3.0));
    assert!(doc.can_undo() && !doc.can_redo());
    doc.undo();
    assert!(!doc.can_undo() && doc.can_redo());
}

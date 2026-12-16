//! The feature list in the side panel: a row per feature, and the rollback
//! marker where it stands.

use std::collections::HashMap;

use iron_oxide::ui::{ListRow, ToolIcon, Tone};

use super::{
    App,
    commands::icon,
    shortcuts::Action,
};
use crate::{
    doc::{Derived, Document, FeatureKind, Source, list_names},
    ui::{self, icons},
};

impl App {
    /// Shows the document's features as they are now: after every change,
    /// preview and new result.
    pub(super) fn show_features(&mut self) {
        ui::show_features(&mut self.ui, feature_rows(&self.doc, &self.derived));
    }
}

/// The feature list's rows: each feature with its icon and name, dimmed past
/// the rollback marker, in the error colour with the reason as its tooltip
/// where the evaluation left it out, "computing" on the last feature of a
/// body whose result is being computed; and the marker's row.
pub(crate) fn feature_rows(doc: &Document, derived: &Derived) -> Vec<ListRow> {
    let features = doc.features();
    let rollback = doc.rollback();
    let error_of = |id| doc.errors().iter().find(|(error_id, _)| *error_id == id).map(|(_, error)| error);
    let mut last_of_body = HashMap::new();
    for (i, feature) in features[..rollback].iter().enumerate() {
        if let Some(body) = feature.result_body()
            && error_of(feature.id).is_none()
        {
            last_of_body.insert(doc.top(body), i);
        }
    }
    let mut rows: Vec<ListRow> = features
        .iter()
        .zip(list_names(features))
        .enumerate()
        .map(|(i, (feature, label))| {
            let error = error_of(feature.id);
            let computing = last_of_body
                .iter()
                .any(|(&body, &last)| last == i && derived.computing(body));
            ListRow {
                label,
                detail: if computing { "computing".into() } else { String::new() },
                icon: feature_icon(&feature.kind),
                tone: match (i >= rollback, error) {
                    (true, _) => Tone::Dimmed,
                    (false, Some(_)) => Tone::Error,
                    (false, None) => Tone::Normal,
                },
                tooltip: error.map(|error| format!("Left out: {error}")).unwrap_or_default(),
                ..Default::default()
            }
        })
        .collect();
    let marker = ListRow {
        label: "Rollback".into(),
        icon: Some(ToolIcon::Lines(icons::ROLLBACK)),
        tone: Tone::Dimmed,
        tooltip: "The features below it are not evaluated".into(),
        ..Default::default()
    };
    rows.insert(rollback, marker);
    rows
}

/// The icon of the command that makes a feature of `kind`.
fn feature_icon(kind: &FeatureKind) -> Option<ToolIcon> {
    let action = match kind {
        FeatureKind::Solid(solid) => match solid.source {
            Source::Import(_) => Action::Import,
            _ => Action::AddMenu,
        },
        FeatureKind::Sketch(_) => Action::ToggleSketch,
        FeatureKind::Extrude(_) => Action::Extrude,
        FeatureKind::Revolve(_) => Action::Revolve,
        FeatureKind::Boolean { op, .. } => Action::Boolean(*op),
        FeatureKind::Hole { .. } => Action::Hole,
    };
    icon(action, false)
}

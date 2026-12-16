//! The two field panels: the side panel's "Body" section shows the active
//! solid's properties, and an edit there is a new command; the adjust panel
//! shows the last operation, and an edit there changes that step in place
//! (`Document::amend`).

use std::f64::consts::TAU;

use iron_oxide::ui::ValueChange;

use super::{
    App, extrude::Extrusion, redraw::RedrawFlags, revolve::Revolution, sweep::Sweep,
    waiting::Waiting,
};
use crate::{
    doc::{
        Body, BodyId, Combine, Command, Feature, FeatureId, FeatureKind, Hole, Recipe, Selected, Solid,
        Source, Space, TransformValue, op_name, transformed,
    },
    kernel::Shape,
    math::{Quat, Transform, Vec3},
    ui::{self, Field, FieldPanel, Row},
};

/// The field panels and what they show.
pub(super) struct Panels {
    /// The active body's fields.
    pub properties: FieldPanel,
    /// The body and kind of shape `properties` were built for (none for an
    /// import or a boolean); `None` before they were built.
    properties_for: Option<Option<(BodyId, Option<u8>)>>,
    /// The last operation's fields, while it can still be changed.
    pub adjust: FieldPanel,
    pub last_op: Option<LastOp>,
}

impl Panels {
    pub fn new() -> Self {
        Self {
            properties: ui::properties(),
            properties_for: None,
            adjust: ui::adjust(),
            last_op: None,
        }
    }
}

/// The last undo step, while its panel can still change it.
#[derive(Clone, Debug)]
pub enum LastOp {
    /// A confirmed `G`, `R` or `S`.
    Transform {
        start: Vec<(FeatureId, Transform)>,
        pivot: Vec3,
        space: Space,
        value: TransformValue,
    },
    /// A body from the add menu: feature `id`, added at index `at`.
    Add {
        at: usize,
        id: FeatureId,
        solid: Solid,
    },
    /// A hole in `target`: feature `id`, added at index `at`.
    Hole {
        at: usize,
        id: FeatureId,
        target: BodyId,
        hole: Hole,
    },
    /// An extrude, also while its tool runs.
    Extrude(Extrusion),
    /// A revolve, also while its tool runs.
    Revolve(Revolution),
}

impl LastOp {
    pub fn title(&self) -> &str {
        match self {
            LastOp::Transform { value, .. } => match value {
                TransformValue::Move(_) => "Move",
                TransformValue::Rotate { .. } => "Rotate",
                TransformValue::Scale(_) => "Scale",
            },
            LastOp::Add { solid, .. } => solid.source.name(),
            LastOp::Hole { .. } => "Hole",
            LastOp::Extrude(_) => "Extrude",
            LastOp::Revolve(_) => "Revolve",
        }
    }

    pub fn rows(&self) -> Vec<Row<'static>> {
        match self {
            LastOp::Transform { value, .. } => vec![match value {
                TransformValue::Move(_) => Row {
                    caption: "Distance",
                    fields: &Field::MOVE,
                },
                TransformValue::Rotate { .. } => Row {
                    caption: "Angle",
                    fields: &[Field::Turn],
                },
                TransformValue::Scale(_) => Row {
                    caption: "Factor",
                    fields: &Field::FACTOR,
                },
            }],
            LastOp::Add { solid, .. } => {
                let mut rows = vec![Row {
                    caption: "Location",
                    fields: &Field::LOCATION,
                }];
                rows.extend(dimension_rows(solid));
                rows
            }
            LastOp::Hole { .. } => vec![
                Row {
                    caption: "Diameter",
                    fields: &[Field::Diameter],
                },
                Row {
                    caption: "Depth",
                    fields: &[Field::Depth],
                },
            ],
            LastOp::Extrude(_) => vec![
                Row {
                    caption: "Regions",
                    fields: &[Field::Regions],
                },
                Row {
                    caption: "Extent",
                    fields: &[Field::Extent],
                },
                Row {
                    caption: "Distance",
                    fields: &[Field::Distance],
                },
                Row {
                    caption: "Result",
                    fields: &[Field::Op],
                },
                Row {
                    caption: "Body",
                    fields: &[Field::Body],
                },
                Row {
                    caption: "",
                    fields: &[Field::Symmetric],
                },
            ],
            LastOp::Revolve(_) => vec![
                Row {
                    caption: "Regions",
                    fields: &[Field::Regions],
                },
                Row {
                    caption: "Axis",
                    fields: &[Field::Axis],
                },
                Row {
                    caption: "Angle",
                    fields: &[Field::Angle],
                },
                Row {
                    caption: "Result",
                    fields: &[Field::Op],
                },
                Row {
                    caption: "Body",
                    fields: &[Field::Body],
                },
            ],
        }
    }

    /// A sweep's values every sweep has.
    pub fn sweep(&self) -> Option<&Sweep> {
        match self {
            LastOp::Extrude(values) => Some(&values.sweep),
            LastOp::Revolve(values) => Some(&values.sweep),
            LastOp::Transform { .. } | LastOp::Add { .. } | LastOp::Hole { .. } => None,
        }
    }

    pub fn sweep_mut(&mut self) -> Option<&mut Sweep> {
        match self {
            LastOp::Extrude(values) => Some(&mut values.sweep),
            LastOp::Revolve(values) => Some(&mut values.sweep),
            LastOp::Transform { .. } | LastOp::Add { .. } | LastOp::Hole { .. } => None,
        }
    }

    /// The value `field` shows, in model units and radians.
    pub fn value(&self, field: Field) -> f64 {
        match (self, field) {
            (LastOp::Transform { value, .. }, field) => match (*value, field) {
                (TransformValue::Move(delta), Field::Move(i)) => delta[i],
                (TransformValue::Rotate { angle, .. }, Field::Turn) => angle,
                (TransformValue::Scale(factors), Field::Factor(i)) => factors[i],
                _ => 0.0,
            },
            (LastOp::Add { solid, .. }, field) => solid_value(solid, field),
            (LastOp::Hole { hole, .. }, Field::Diameter) => hole.diameter,
            (LastOp::Hole { hole, .. }, Field::Depth) => hole.depth,
            (LastOp::Hole { .. }, _) => 0.0,
            (LastOp::Extrude(values), Field::Distance) => values.distance,
            (LastOp::Extrude(values), Field::Op) => values.sweep.op_index(),
            (LastOp::Extrude(values), Field::Symmetric) => f64::from(u8::from(values.symmetric)),
            (LastOp::Extrude(values), Field::Extent) => f64::from(u8::from(values.through)),
            (LastOp::Extrude(_), _) => 0.0,
            (LastOp::Revolve(values), Field::Angle) => values.angle,
            (LastOp::Revolve(values), Field::Op) => values.sweep.op_index(),
            (LastOp::Revolve(_), _) => 0.0,
        }
    }

    /// The operation with `field` set to `value`, or why it cannot be.
    pub fn with(&self, field: Field, value: f64) -> Result<LastOp, String> {
        let mut op = self.clone();
        match &mut op {
            LastOp::Transform { value: v, .. } => match (v, field) {
                (TransformValue::Move(delta), Field::Move(i)) => *delta = set(*delta, i, value),
                (TransformValue::Rotate { angle, .. }, Field::Turn) => *angle = value,
                (TransformValue::Scale(factors), Field::Factor(i)) => {
                    *factors = set(*factors, i, value)
                }
                _ => {}
            },
            LastOp::Add { solid, .. } => *solid = solid_with(solid, field, value),
            LastOp::Hole { hole, .. } => match field {
                Field::Diameter => hole.diameter = value,
                Field::Depth => hole.depth = value,
                _ => {}
            },
            LastOp::Extrude(values) => match field {
                Field::Distance => {
                    values.distance = value;
                    values.through = false;
                }
                Field::Op => values.choose_op(value)?,
                Field::Symmetric => values.symmetric = value != 0.0,
                Field::Extent => values.set_through(value != 0.0)?,
                _ => {}
            },
            LastOp::Revolve(values) => match field {
                Field::Angle => values.angle = value.clamp(-TAU, TAU),
                Field::Op => values.sweep.choose_op(value)?,
                _ => {}
            },
        }
        Ok(op)
    }

    /// The command of the step as the operation stands.
    pub fn command(&self) -> Command {
        match self {
            LastOp::Transform {
                start,
                pivot,
                space,
                value,
            } => transformed(start, *pivot, *value, *space),
            LastOp::Add { at, id, solid } => Command::AddFeatures(vec![(
                *at,
                Feature {
                    id: *id,
                    kind: FeatureKind::Solid(solid.clone()),
                },
            )]),
            LastOp::Hole {
                at,
                id,
                target,
                hole,
            } => Command::AddFeatures(vec![(
                *at,
                Feature {
                    id: *id,
                    kind: FeatureKind::Hole {
                        target: *target,
                        hole: *hole,
                    },
                },
            )]),
            LastOp::Extrude(values) => values.command(),
            LastOp::Revolve(values) => values.command(),
        }
    }
}

/// The rows of a solid's properties.
fn solid_rows(solid: &Solid) -> Vec<Row<'static>> {
    let mut rows = vec![
        Row {
            caption: "Location",
            fields: &Field::LOCATION,
        },
        Row {
            caption: "Rotation",
            fields: &Field::ROTATION,
        },
        Row {
            caption: "Scale",
            fields: &Field::SCALE,
        },
    ];
    rows.extend(dimension_rows(solid));
    rows
}

fn dimension_rows(solid: &Solid) -> impl Iterator<Item = Row<'static>> {
    let names = solid.source.shape().map_or(&[][..], Shape::dimension_names);
    names
        .iter()
        .zip(&Field::DIMENSIONS)
        .map(|(name, field)| Row {
            caption: name,
            fields: std::slice::from_ref(field),
        })
}

/// The value of `field` for `solid`, in model units and radians.
pub fn solid_value(solid: &Solid, field: Field) -> f64 {
    let t = &solid.transform;
    match field {
        Field::Location(i) => t.translation[i],
        Field::Rotation(i) => t.rotation.to_euler()[i],
        Field::Scale(i) => t.scale[i],
        Field::Dimension(i) => solid
            .source
            .shape()
            .map_or(0.0, |shape| shape.dimensions()[i]),
        Field::Move(_)
        | Field::Turn
        | Field::Factor(_)
        | Field::Diameter
        | Field::Depth
        | Field::Distance
        | Field::Op
        | Field::Symmetric
        | Field::Angle
        | Field::Regions
        | Field::Axis
        | Field::Body
        | Field::Extent => 0.0,
    }
}

/// `solid` with `field` set to `value`.
pub fn solid_with(solid: &Solid, field: Field, value: f64) -> Solid {
    let mut solid = solid.clone();
    let t = &mut solid.transform;
    match field {
        Field::Location(i) => t.translation = set(t.translation, i, value),
        Field::Rotation(i) => t.rotation = Quat::from_euler(set(t.rotation.to_euler(), i, value)),
        Field::Scale(i) => t.scale = set(t.scale, i, value),
        Field::Dimension(i) => {
            if let Source::Shape(shape) = &mut solid.source {
                *shape = shape.with_dimension(i, value);
            }
        }
        Field::Move(_)
        | Field::Turn
        | Field::Factor(_)
        | Field::Diameter
        | Field::Depth
        | Field::Distance
        | Field::Op
        | Field::Symmetric
        | Field::Angle
        | Field::Regions
        | Field::Axis
        | Field::Body
        | Field::Extent => {}
    }
    solid
}

/// The command that gives a solid placed by feature `id`, now `solid`, the
/// edited `edited`: its feature's shape, or its placement.
pub fn solid_command(id: FeatureId, solid: &Solid, edited: &Solid) -> Command {
    match edited.source != solid.source {
        true => Command::SetFeatures(vec![Feature {
            id,
            kind: FeatureKind::Solid(edited.clone()),
        }]),
        false => Command::SetTransforms(vec![(id, edited.transform)]),
    }
}

fn set(mut v: Vec3, i: usize, value: f64) -> Vec3 {
    v[i] = value;
    v
}

impl App {
    /// Makes `op` the operation the adjust panel changes, or with `None`
    /// hides the panel.
    pub(super) fn set_last_op(&mut self, mut op: Option<LastOp>) {
        if self.waiting.as_ref().is_some_and(|w| w.field().is_some()) {
            self.stop_waiting();
        }
        if let Some(LastOp::Extrude(values)) = &mut op {
            values.follow(&self.doc);
        }
        if let Some(op) = &op {
            self.panels
                .adjust
                .build(&mut self.ui, op.title(), &op.rows(), &self.display);
            self.panels
                .adjust
                .show_values(&mut self.ui, &self.display, |field| op.value(field));
        }
        ui::show_adjust(&mut self.ui, op.is_some());
        self.panels.last_op = op;
        self.show_picks();
    }

    /// Makes `op` the last step's values, in place (`Document::amend`).
    pub(super) fn amend_last_op(&mut self, op: LastOp) {
        self.doc.amend(op.command());
        self.show_last_op(op);
        self.show_picks();
        self.document_previewed(self.doc.mark_before_last());
    }

    /// Shows what the last operation's selection fields hold, the one
    /// picking lit: a region by its place among its sketch's, the axis by
    /// its entity.
    pub(super) fn show_picks(&mut self) {
        let Some(op) = &self.panels.last_op else {
            return;
        };
        let Some(sweep) = op.sweep() else { return };
        let picking = self.waiting.as_ref().and_then(Waiting::field);
        let all = self.doc.regions(sweep.sketch);
        let regions: Vec<String> = (sweep.regions.iter())
            .map(|name| match all.iter().position(|r| r.name == *name) {
                Some(i) => format!("Region {}", i + 1),
                None => "Region (gone)".to_string(),
            })
            .collect();
        let panel = &mut self.panels.adjust;
        panel.show_pick(
            &mut self.ui,
            Field::Regions,
            &regions,
            regions.len() > 1,
            picking == Some(Field::Regions),
        );
        let tops: Vec<BodyId> = self.doc.tops().map(|body| body.id).collect();
        let body = match sweep.combine() {
            Combine::New => "No body".to_string(),
            Combine::With(_, target) => match tops.iter().position(|&id| id == target) {
                Some(i) => format!("Body {}", i + 1),
                None => "Body (gone)".to_string(),
            },
        };
        panel.show_pick(&mut self.ui, Field::Body, &[body], false, picking == Some(Field::Body));
        if let LastOp::Revolve(values) = op {
            let reference = self
                .doc
                .sketch(sweep.sketch)
                .is_some_and(|s| s.is_reference(values.axis));
            let axis = format!(
                "{} {}",
                if reference { "Edge" } else { "Line" },
                values.axis.0
            );
            panel.show_pick(
                &mut self.ui,
                Field::Axis,
                &[axis],
                false,
                picking == Some(Field::Axis),
            );
        }
    }

    /// The × of item `i` of a selection field: takes the region out.
    pub(super) fn remove_pick_item(&mut self, field: Field, i: usize) {
        let Some(mut op) = self.panels.last_op.clone() else {
            return;
        };
        let Some(sweep) = op.sweep_mut() else { return };
        if field != Field::Regions || i >= sweep.regions.len() || sweep.regions.len() == 1 {
            return;
        }
        let name = sweep.regions.remove(i);
        let sketch = sweep.sketch;
        if self.selection.remove(&[Selected::Region(sketch, name)]) {
            self.redraw.mark(RedrawFlags::SELECTION);
        }
        self.amend_last_op(op);
    }

    /// Shows new values of the operation the panel was built for.
    pub(super) fn show_last_op(&mut self, mut op: LastOp) {
        if let LastOp::Extrude(values) = &mut op {
            values.follow(&self.doc);
        }
        self.panels
            .adjust
            .show_values(&mut self.ui, &self.display, |field| op.value(field));
        self.panels.last_op = Some(op);
    }

    /// Builds both panels again, for a new unit or number of decimals.
    pub(super) fn rebuild_panels(&mut self) {
        self.panels.properties_for = None;
        self.show_properties();
        let op = self.panels.last_op.take();
        self.set_last_op(op);
    }

    /// A field's `UiEvent::Value`, from either panel.
    pub(super) fn field_changed(&mut self, message: u16, change: ValueChange) {
        if let Some(field) = self.panels.properties.field(message) {
            self.edit_property(field, change);
        } else if let Some(field) = self.panels.adjust.field(message) {
            self.adjust_last_op(field, change);
        }
    }

    /// An edit in the last operation's panel: previews and the commit
    /// change the step in place, a cancel restores it. While a tool
    /// previews its operation the step is not there yet, so an edit that
    /// arrives then (typing in the panel the tool's start ended) changes
    /// nothing.
    pub(super) fn adjust_last_op(&mut self, field: Field, change: ValueChange) {
        if self.doc.previewing() {
            return;
        }
        let Some(op) = &self.panels.last_op else {
            return;
        };
        let changed = match change {
            ValueChange::Begin(_) => return,
            ValueChange::Preview(shown) | ValueChange::Commit(shown) => {
                op.with(field, field.model(shown, &self.display))
            }
            ValueChange::Cancel(_) => Ok(op.clone()),
        };
        let changed = match changed {
            Ok(changed) => changed,
            Err(reason) => {
                self.notice = Some(reason);
                let op = op.clone();
                self.show_last_op(op);
                return;
            }
        };
        self.doc.amend(changed.command());
        if let ValueChange::Commit(_) = change {
            self.panels.last_op = Some(changed);
        }
        self.document_previewed(self.doc.mark_before_last());
    }

    /// An edit in the active solid's properties: previews, then one undo step.
    fn edit_property(&mut self, field: Field, change: ValueChange) {
        let active = self
            .active_solid()
            .and_then(|id| Some((self.doc.placement(id)?.0, self.doc.solid(id)?.clone())));
        let Some((id, solid)) = active else {
            return;
        };
        match change {
            ValueChange::Begin(_) => {}
            ValueChange::Preview(shown) | ValueChange::Commit(shown) => {
                let edited = solid_with(&solid, field, field.model(shown, &self.display));
                let command = solid_command(id, &solid, &edited);
                match change {
                    ValueChange::Commit(_) => {
                        self.commit(command);
                    }
                    _ => {
                        self.doc.preview(command);
                        self.document_previewed(self.doc.mark());
                    }
                }
            }
            ValueChange::Cancel(_) => {
                if self.doc.cancel() {
                    self.document_previewed(self.doc.mark());
                }
            }
        }
    }

    /// Shows the active solid's properties, rebuilt when the solid or its
    /// kind of shape changed; for a boolean as a whole, its name.
    pub(super) fn show_properties(&mut self) {
        let solid = self
            .active_solid()
            .and_then(|id| Some((id, self.doc.solid(id)?.clone())));
        let boolean = match self.active_body().and_then(|id| self.doc.body(id)) {
            Some(Body {
                id,
                recipe: Recipe::Boolean { op, .. },
            }) if solid.is_none() => Some((*id, *op)),
            _ => None,
        };
        let built_for = match (&solid, boolean) {
            (Some((id, solid)), _) => Some((*id, solid.source.shape().map(|shape| shape.key().0))),
            (None, Some((id, _))) => Some((id, None)),
            (None, None) => None,
        };
        let panel = &mut self.panels.properties;
        if self.panels.properties_for != Some(built_for) {
            self.panels.properties_for = Some(built_for);
            match (&solid, boolean) {
                (Some((_, solid)), _) => panel.build(
                    &mut self.ui,
                    solid.source.name(),
                    &solid_rows(solid),
                    &self.display,
                ),
                (None, Some((_, op))) => panel.note(&mut self.ui, op_name(op)),
                (None, None) => panel.note(&mut self.ui, "Nothing selected"),
            }
        }
        if let Some((_, solid)) = solid {
            panel.show_values(&mut self.ui, &self.display, |field| {
                solid_value(&solid, field)
            });
        }
    }
}

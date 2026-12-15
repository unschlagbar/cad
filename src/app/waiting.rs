//! What waits for clicks in the viewport without a modal, so the UI stays
//! live meanwhile: the Hole tool's face, and the regions or the axis the
//! adjust panel picks again for the last sweep. Esc stops it.

use super::{App, properties::LastOp, redraw::RedrawFlags};
use crate::{
    doc::{FeatureId, Selected},
    kernel::region::RegionName,
    math::Vec3,
    sketch::EntityId,
    ui::Field,
};

pub enum Waiting {
    /// The Hole tool: a click on a face places a hole.
    Hole,
    /// The last revolve's axis: a click on a line of its sketch.
    Axis {
        /// The line under the cursor, with its ends in the world.
        hovered: Option<(EntityId, [Vec3; 2])>,
    },
    /// The last sweep's regions: clicks toggle regions of its sketch.
    Regions,
    /// The body the last sweep's op takes: a click on a body.
    Body,
}

impl Waiting {
    /// The adjust panel's pick field it fills.
    pub fn field(&self) -> Option<Field> {
        match self {
            Waiting::Hole => None,
            Waiting::Axis { .. } => Some(Field::Axis),
            Waiting::Regions => Some(Field::Regions),
            Waiting::Body => Some(Field::Body),
        }
    }
}

impl App {
    /// Starts waiting for `waiting`, ending what waited before.
    pub(super) fn start_waiting(&mut self, waiting: Waiting) {
        self.stop_waiting();
        if let Waiting::Regions = waiting
            && let Some((sketch, regions)) = self.last_regions()
        {
            let items = regions.into_iter().map(|name| Selected::Region(sketch, name));
            self.selection.replace(items);
        }
        self.waiting = Some(waiting);
        self.show_picks();
        self.refresh_hover();
        self.redraw.mark(RedrawFlags::SELECTION | RedrawFlags::OVERLAY);
    }

    /// Stops waiting, if anything waits.
    pub(super) fn stop_waiting(&mut self) {
        if self.waiting.take().is_some() {
            self.show_picks();
            self.refresh_hover();
            self.redraw.mark(RedrawFlags::SELECTION | RedrawFlags::OVERLAY);
        }
    }

    /// A click on a pick field of the adjust panel: picks again, or stops
    /// picking when it already does.
    pub(super) fn pick_field_clicked(&mut self, field: Field) {
        if self.waiting.as_ref().and_then(Waiting::field) == Some(field) {
            return self.stop_waiting();
        }
        match field {
            Field::Axis => self.start_waiting(Waiting::Axis { hovered: None }),
            Field::Regions => self.start_waiting(Waiting::Regions),
            Field::Body => self.start_waiting(Waiting::Body),
            _ => {}
        }
    }

    /// The sketch the last sweep takes its regions and axis from.
    pub(super) fn last_sketch(&self) -> Option<FeatureId> {
        Some(self.panels.last_op.as_ref()?.sweep()?.sketch)
    }

    /// The last sweep's regions, with their sketch.
    fn last_regions(&self) -> Option<(FeatureId, Vec<RegionName>)> {
        let sweep = self.panels.last_op.as_ref()?.sweep()?;
        Some((sweep.sketch, sweep.regions.clone()))
    }

    /// The cursor moved while the last revolve's axis is picked.
    pub(super) fn hover_waiting_axis(&mut self, cursor: Option<[f64; 2]>) {
        let line = match (cursor, self.last_sketch()) {
            (Some(cursor), Some(sketch)) => self.line_under(sketch, cursor),
            _ => None,
        };
        if let Some(Waiting::Axis { hovered }) = &mut self.waiting
            && hovered.map(|(id, _)| id) != line.map(|(id, _)| id)
        {
            *hovered = line;
            self.redraw.mark(RedrawFlags::OVERLAY);
        }
    }

    /// A click while the axis, the regions or the body are picked: the
    /// hovered line is the axis, the hovered region of the sketch is added
    /// or taken out, or the hovered body is the one the op takes.
    pub(super) fn waiting_clicked(&mut self) {
        let Some(op) = self.panels.last_op.clone() else { return };
        let changed = match &self.waiting {
            Some(Waiting::Axis { hovered: Some((line, _)) }) => match op {
                LastOp::Revolve(mut values) => {
                    values.axis = *line;
                    Some(LastOp::Revolve(values))
                }
                _ => None,
            },
            Some(Waiting::Regions) => {
                let Some(Selected::Region(sketch, name)) = self.hover_target() else { return };
                let mut op = op;
                let Some(sweep) = op.sweep_mut() else { return };
                match sweep.regions.iter().position(|r| *r == name) {
                    Some(_) if sweep.regions.len() == 1 => {
                        self.notice = Some("A sweep keeps at least one region".into());
                        return;
                    }
                    Some(i) => drop(sweep.regions.remove(i)),
                    None => sweep.regions.push(name.clone()),
                }
                self.selection.toggle(Selected::Region(sketch, name));
                self.redraw.mark(RedrawFlags::SELECTION);
                Some(op)
            }
            Some(Waiting::Body) => {
                let Some(Selected::Body(body)) = self.hover_target() else { return };
                let mut op = op;
                let Some(sweep) = op.sweep_mut() else { return };
                if let Err(why) = sweep.take_body(body) {
                    self.notice = Some(why.into());
                    return;
                }
                Some(op)
            }
            _ => None,
        };
        let Some(changed) = changed else { return };
        self.amend_last_op(changed);
        if let Some(Waiting::Axis { .. } | Waiting::Body) = self.waiting {
            self.stop_waiting();
        }
    }
}

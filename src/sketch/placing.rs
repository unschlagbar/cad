//! Which dimension places a curve: what pushing or pulling the face swept
//! from it changes.

use super::{ConstraintId, Entity, EntityId, Measured, Sketch};

/// A dimension that moves a curve, and how far: millimetres of the curve's
/// move along the way it is pushed per unit of the value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placing {
    pub constraint: ConstraintId,
    pub value: f64,
    pub per_value: f64,
}

/// A curve point within this of a dimension's end is that end.
const ON: f64 = 1e-6;

impl Sketch {
    /// The dimension that places `curve` along `outward` at `at`, a point
    /// of it: of the dimensions that measure a length, those with an end on
    /// the curve (or its own radius or diameter) first, then those measured
    /// closest along `outward`, then the newest; the first whose change
    /// moves the curve there, tried on a copy. `None` where none does.
    pub fn placing(&self, curve: EntityId, at: [f64; 2], outward: [f64; 2]) -> Option<Placing> {
        let mut ranked: Vec<(bool, f64, ConstraintId)> = (self.constraints())
            .filter_map(|(id, constraint)| {
                let rank = match self.measured(constraint)? {
                    Measured::Span { from, to, along } => {
                        let on = |p| self.distance_to(curve, p).is_some_and(|d| d < ON);
                        (on(from) || on(to), (along[0] * outward[0] + along[1] * outward[1]).abs())
                    }
                    Measured::Curve { .. } => (constraint.entities().contains(&curve), 1.0),
                    Measured::Angle { .. } => return None,
                };
                Some((rank.0, rank.1, id))
            })
            .collect();
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.total_cmp(&a.1)).then(b.2.0.cmp(&a.2.0)));
        let before = self.offset(curve, at, outward)?;
        ranked.into_iter().find_map(|(_, _, id)| {
            let value = self.constraint(id)?.value()?;
            let step = 1e-3 * value.abs().max(1.0);
            let mut tried = self.clone();
            tried.set_value(id, value + step).ok()?;
            let per_value = (tried.offset(curve, at, outward)? - before) / step;
            (per_value.abs() > 0.1).then_some(Placing { constraint: id, value, per_value })
        })
    }

    /// How far from `at` along `outward` the curve lies, the crossing
    /// nearest `at`.
    fn offset(&self, curve: EntityId, at: [f64; 2], outward: [f64; 2]) -> Option<f64> {
        let dot = |a: [f64; 2], b: [f64; 2]| a[0] * b[0] + a[1] * b[1];
        match *self.entity(curve)? {
            Entity::Line { start, end } => {
                let (a, b) = (self.point(start)?, self.point(end)?);
                let across = [a[1] - b[1], b[0] - a[0]];
                let facing = dot(outward, across);
                (facing.abs() > 1e-12).then(|| dot([a[0] - at[0], a[1] - at[1]], across) / facing)
            }
            Entity::Circle { center, .. } | Entity::Arc { center, .. } => {
                let (c, r) = (self.point(center)?, self.radius(curve)?);
                let w = [at[0] - c[0], at[1] - c[1]];
                let half = dot(w, outward);
                let root = (half * half - dot(w, w) + r * r).sqrt();
                let [near, far] = [-half - root, -half + root];
                (root.is_finite()).then(|| if near.abs() < far.abs() { near } else { far })
            }
            Entity::Point { .. } => None,
        }
    }
}

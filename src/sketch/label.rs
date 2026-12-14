//! What a dimension measures, and where its label stands. A label is kept
//! in the dimension's own frame, so it follows what it measures.

use super::{Constraint, ConstraintId, Entity, Sketch};

/// What a dimension measures, in the sketch's coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Measured {
    /// A length or distance from one place to another, measured along the
    /// unit direction `along`: the way from one to the other, or an axis.
    Span { from: [f64; 2], to: [f64; 2], along: [f64; 2] },
    /// A circle's or arc's radius or diameter.
    Curve { center: [f64; 2], radius: f64 },
    /// The turn from one line's direction to another's, counter-clockwise,
    /// around where the lines meet (between their middles where they never
    /// do); `reach` is how far the nearer middle lies from there.
    Angle { at: [f64; 2], from: f64, sweep: f64, reach: f64 },
}

impl Measured {
    /// The span from `from` to `to`, measured along the way between them.
    pub fn span(from: [f64; 2], to: [f64; 2]) -> Self {
        let d = [to[0] - from[0], to[1] - from[1]];
        let length = d[0].hypot(d[1]);
        let along = if length > 0.0 { [d[0] / length, d[1] / length] } else { [1.0, 0.0] };
        Self::Span { from, to, along }
    }

    /// The frame a label is kept in: its origin and its x axis.
    fn frame(&self) -> ([f64; 2], [f64; 2]) {
        match *self {
            Self::Span { from, to, along } => ([(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0], along),
            Self::Curve { center, .. } => (center, [1.0, 0.0]),
            Self::Angle { at, from, .. } => (at, [from.cos(), from.sin()]),
        }
    }
}

impl Sketch {
    /// What the dimension `constraint` measures; `None` for a geometric constraint.
    pub fn measured(&self, constraint: &Constraint) -> Option<Measured> {
        let ends = |line| match *self.entity(line)? {
            Entity::Line { start, end } => Some((self.point(start)?, self.point(end)?)),
            _ => None,
        };
        Some(match *constraint {
            Constraint::Length { line, .. } => {
                let (a, b) = ends(line)?;
                Measured::span(a, b)
            }
            Constraint::Distance { a, b, .. } => Measured::span(self.point(a)?, self.point(b)?),
            Constraint::AxisDistance { a, b, vertical, .. } => {
                let along = if vertical { [0.0, 1.0] } else { [1.0, 0.0] };
                Measured::Span { from: self.point(a)?, to: self.point(b)?, along }
            }
            Constraint::LineDistance { point, line, .. } => {
                let ((a, b), q) = (ends(line)?, self.point(point)?);
                let d = [b[0] - a[0], b[1] - a[1]];
                let t = ((q[0] - a[0]) * d[0] + (q[1] - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]);
                Measured::span([a[0] + d[0] * t, a[1] + d[1] * t], q)
            }
            Constraint::Radius { curve, .. } | Constraint::Diameter { curve, .. } => {
                let center = match *self.entity(curve)? {
                    Entity::Circle { center, .. } | Entity::Arc { center, .. } => self.point(center)?,
                    _ => return None,
                };
                Measured::Curve { center, radius: self.radius(curve)? }
            }
            Constraint::Angle { a, b, value } => {
                let ((p, q), (r, s)) = (ends(a)?, ends(b)?);
                let (u, v) = ([q[0] - p[0], q[1] - p[1]], [s[0] - r[0], s[1] - r[1]]);
                let cross = u[0] * v[1] - u[1] * v[0];
                let at = match cross.abs() > 1e-12 * u[0].hypot(u[1]) * v[0].hypot(v[1]) {
                    true => {
                        let t = ((r[0] - p[0]) * v[1] - (r[1] - p[1]) * v[0]) / cross;
                        [p[0] + u[0] * t, p[1] + u[1] * t]
                    }
                    false => [(p[0] + q[0] + r[0] + s[0]) / 4.0, (p[1] + q[1] + r[1] + s[1]) / 4.0],
                };
                let reach = |m: [f64; 2], n: [f64; 2]| ((m[0] + n[0]) / 2.0 - at[0]).hypot((m[1] + n[1]) / 2.0 - at[1]);
                Measured::Angle { at, from: u[1].atan2(u[0]), sweep: value, reach: reach(p, q).min(reach(r, s)) }
            }
            _ => return None,
        })
    }

    /// Where the label of dimension `id` stands; `None` while it was never placed.
    pub fn label(&self, id: ConstraintId) -> Option<[f64; 2]> {
        let [x, y] = *self.labels.get(&id)?;
        let (origin, along) = self.measured(self.constraint(id)?)?.frame();
        Some([origin[0] + along[0] * x - along[1] * y, origin[1] + along[1] * x + along[0] * y])
    }

    /// Puts the label of dimension `id` at `at`; false for no dimension.
    pub fn place_label(&mut self, id: ConstraintId, at: [f64; 2]) -> bool {
        let Some(measured) = self.constraint(id).and_then(|c| self.measured(c)) else { return false };
        let (origin, along) = measured.frame();
        let d = [at[0] - origin[0], at[1] - origin[1]];
        self.labels.insert(id, [d[0] * along[0] + d[1] * along[1], d[1] * along[0] - d[0] * along[1]]);
        true
    }

    /// The labels placed, each in its dimension's frame, as a file keeps them.
    pub fn placed_labels(&self) -> impl Iterator<Item = (ConstraintId, [f64; 2])> + '_ {
        self.labels.iter().map(|(&id, &at)| (id, at))
    }
}

//! Drawing into a sketch as the sketch tools do: positions snapped to the
//! points and curves near them, and the constraints a drawing implies
//! (a shared point, a point on a curve, a line nearly level or upright made
//! so) added with the geometry. Each operation changes the sketch whole or
//! not at all.

use super::{Constraint, Entity, EntityId, Refused, Sketch};

/// How far from level or upright a drawn line is made so, in radians.
pub const INFER_ANGLE: f64 = 0.05;

/// Where a drawn point goes: an existing point, a line's middle, a place on
/// a curve, or a free place, in sketch coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    Point(EntityId),
    /// The middle of a line, held there.
    Middle(EntityId),
    On { curve: EntityId, at: [f64; 2] },
    Free([f64; 2]),
}

impl Sketch {
    /// The entity nearest `at` within `reach`: a point before any curve, and
    /// of each the sketch's own before references (a line drawn on a model
    /// edge is taken, not the edge), skipping `skip` and references' handles.
    pub fn nearest(&self, at: [f64; 2], reach: f64, skip: &[EntityId]) -> Option<EntityId> {
        let within = |points: bool, references: bool| {
            (self.entities.iter())
                .filter(|(id, e)| matches!(e, Entity::Point { .. }) == points && self.is_reference(**id) == references)
                .filter(|(id, _)| !skip.contains(id) && !(points && self.is_handle(**id)))
                .filter_map(|(&id, _)| Some((id, self.distance_to(id, at)?)))
                .filter(|&(_, d)| d <= reach)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(id, _)| id)
        };
        (within(true, false).or_else(|| within(true, true)))
            .or_else(|| within(false, false))
            .or_else(|| within(false, true))
    }

    /// Where a point drawn at `at` goes: onto the nearest point or line's
    /// middle within `reach`, else the nearest curve (none in `skip`), else
    /// where it is.
    pub fn anchor(&self, at: [f64; 2], reach: f64, skip: &[EntityId]) -> Anchor {
        let nearest = self.nearest(at, reach, skip);
        let distance = |p: [f64; 2]| (p[0] - at[0]).hypot(p[1] - at[1]);
        let point = nearest.and_then(|id| self.point(id));
        if let Some(line) = self.nearest_middle(at, reach, skip)
            && self.middle(line).is_some_and(|middle| point.is_none_or(|p| distance(p) > distance(middle)))
        {
            return Anchor::Middle(line);
        }
        match nearest {
            Some(id) if self.point(id).is_some() => Anchor::Point(id),
            Some(curve) => Anchor::On { curve, at: self.closest_on(curve, at).unwrap_or(at) },
            None => Anchor::Free(at),
        }
    }

    /// An anchor's position.
    pub fn anchor_at(&self, anchor: Anchor) -> Option<[f64; 2]> {
        match anchor {
            Anchor::Point(id) => self.point(id),
            Anchor::Middle(line) => self.middle(line),
            Anchor::On { at, .. } | Anchor::Free(at) => Some(at),
        }
    }

    /// The middle of a line.
    pub fn middle(&self, line: EntityId) -> Option<[f64; 2]> {
        let Entity::Line { start, end } = *self.entities.get(&line)? else { return None };
        let (a, b) = (self.point(start)?, self.point(end)?);
        Some([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0])
    }

    /// The line of the sketch's own whose middle is nearest `at` within
    /// `reach`, skipping `skip`. A reference line runs between handles, not
    /// the model edge's ends, so it has no middle to snap to.
    fn nearest_middle(&self, at: [f64; 2], reach: f64, skip: &[EntityId]) -> Option<EntityId> {
        (self.entities.keys())
            .filter(|&&id| !self.is_reference(id) && !skip.contains(&id))
            .filter_map(|&id| Some((id, self.middle(id)?)))
            .map(|(id, m)| (id, (m[0] - at[0]).hypot(m[1] - at[1])))
            .filter(|&(_, d)| d <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }

    /// A line from `from` to `to`, made level or upright when it nearly is.
    /// Returns the line and its end point.
    pub fn draw_line(&mut self, from: Anchor, to: Anchor) -> Option<(EntityId, EntityId)> {
        self.drawing(|s| {
            let (a, b) = (s.anchored(from)?, s.anchored(to)?);
            let line = s.add_line(a, b)?;
            let (p, q) = (s.point(a)?, s.point(b)?);
            let (dx, dy) = ((q[0] - p[0]).abs(), (q[1] - p[1]).abs());
            if dy <= dx * INFER_ANGLE.tan() {
                let _ = s.constrain(Constraint::Horizontal(line));
            } else if dx <= dy * INFER_ANGLE.tan() {
                let _ = s.constrain(Constraint::Vertical(line));
            }
            Some((line, b))
        })
    }

    pub fn draw_circle(&mut self, center: Anchor, radius: f64) -> Option<EntityId> {
        self.drawing(|s| {
            let c = s.anchored(center)?;
            s.add_circle(c, radius)
        })
    }

    /// An arc around `center` from `start` to the direction of `end`, the
    /// shorter way round.
    pub fn draw_arc(&mut self, center: Anchor, start: Anchor, end: Anchor) -> Option<EntityId> {
        self.drawing(|s| {
            let (c, a) = (s.anchored(center)?, s.anchored(start)?);
            let (o, p, e) = (s.point(c)?, s.point(a)?, s.anchor_at(end)?);
            let (r, d) = ((p[0] - o[0]).hypot(p[1] - o[1]), (e[0] - o[0]).hypot(e[1] - o[1]));
            if r == 0.0 || d == 0.0 {
                return None;
            }
            // A new end point on the circle, so the arc moves no point it does not own.
            let b = s.add_point([o[0] + (e[0] - o[0]) * r / d, o[1] + (e[1] - o[1]) * r / d]);
            let cross = (p[0] - o[0]) * (e[1] - o[1]) - (p[1] - o[1]) * (e[0] - o[0]);
            // Arcs run counter-clockwise: a clockwise one starts at its end.
            let arc = match cross >= 0.0 {
                true => s.add_arc(c, a, b)?,
                false => s.add_arc(c, b, a)?,
            };
            match end {
                Anchor::Point(q) => {
                    let _ = s.constrain(Constraint::Coincident(b, q));
                }
                Anchor::Middle(line) => {
                    let _ = s.constrain(Constraint::Midpoint(b, line));
                }
                Anchor::On { curve, .. } => s.on_curve(b, curve),
                Anchor::Free(_) => {}
            }
            Some(arc)
        })
    }

    /// A rectangle with level and upright sides between opposite corners.
    /// Returns its sides, bottom, right, top, left as drawn from `a`.
    pub fn draw_rectangle(&mut self, a: Anchor, c: Anchor) -> Option<[EntityId; 4]> {
        self.drawing(|s| {
            let (p, q) = (s.anchor_at(a)?, s.anchor_at(c)?);
            if p[0] == q[0] || p[1] == q[1] {
                return None;
            }
            let first = s.anchored(a)?;
            let second = s.add_point([q[0], p[1]]);
            let third = s.anchored(c)?;
            let fourth = s.add_point([p[0], q[1]]);
            let corners = [first, second, third, fourth];
            let sides = [0, 1, 2, 3].map(|i| s.add_line(corners[i], corners[(i + 1) % 4]));
            let sides = [sides[0]?, sides[1]?, sides[2]?, sides[3]?];
            for (i, &side) in sides.iter().enumerate() {
                let level = match i % 2 {
                    0 => Constraint::Horizontal(side),
                    _ => Constraint::Vertical(side),
                };
                let _ = s.constrain(level);
            }
            Some(sides)
        })
    }

    /// Runs `draw` on a copy and keeps it only when it succeeds.
    fn drawing<T>(&mut self, draw: impl FnOnce(&mut Sketch) -> Option<T>) -> Option<T> {
        let mut next = self.clone();
        let made = draw(&mut next)?;
        *self = next;
        Some(made)
    }

    /// The point of an anchor: the existing one, or a new one, held on its curve.
    fn anchored(&mut self, anchor: Anchor) -> Option<EntityId> {
        match anchor {
            Anchor::Point(id) => self.point(id).map(|_| id),
            Anchor::Middle(line) => {
                let point = self.add_point(self.middle(line)?);
                let _ = self.constrain(Constraint::Midpoint(point, line));
                Some(point)
            }
            Anchor::On { curve, at } => {
                let point = self.add_point(at);
                self.on_curve(point, curve);
                Some(point)
            }
            Anchor::Free(at) => Some(self.add_point(at)),
        }
    }

    /// Joins an existing point to where it snapped, as a drawn point is:
    /// one with a point, in a line's middle, or on a curve.
    pub fn attach(&mut self, point: EntityId, anchor: Anchor) -> Result<(), Refused> {
        let constraint = match anchor {
            Anchor::Point(into) => return self.join(point, into),
            Anchor::Middle(line) => Constraint::Midpoint(point, line),
            Anchor::On { curve, .. } => self.on(point, curve),
            Anchor::Free(_) => return Ok(()),
        };
        self.constrain(constraint).map(|_| ())
    }

    /// The constraint that holds `point` on `curve`.
    fn on(&self, point: EntityId, curve: EntityId) -> Constraint {
        match self.entities.get(&curve) {
            Some(Entity::Line { .. }) => Constraint::PointOnLine(point, curve),
            _ => Constraint::PointOnCurve(point, curve),
        }
    }

    /// The points that move with `point` when it is dragged onto a snap:
    /// itself and the curves on it with their other points, which it never
    /// snaps to.
    pub fn attached(&self, point: EntityId) -> Vec<EntityId> {
        let mut ids = vec![point];
        for (&id, entity) in &self.entities {
            let points = entity.points();
            if points.contains(&point) {
                ids.push(id);
                ids.extend(points.into_iter().filter(|&p| p != point));
            }
        }
        ids
    }

    fn on_curve(&mut self, point: EntityId, curve: EntityId) {
        let _ = self.constrain(self.on(point, curve));
    }

    /// How far `at` is from an entity: from a point, a line segment, a
    /// circle or an arc.
    pub fn distance_to(&self, id: EntityId, at: [f64; 2]) -> Option<f64> {
        let near = match self.entities.get(&id)? {
            Entity::Point { at: p } => *p,
            _ => self.closest_on(id, at)?,
        };
        Some((near[0] - at[0]).hypot(near[1] - at[1]))
    }

    /// The point of a curve nearest `at`.
    fn closest_on(&self, id: EntityId, at: [f64; 2]) -> Option<[f64; 2]> {
        match *self.entities.get(&id)? {
            Entity::Point { at } => Some(at),
            Entity::Line { start, end } => {
                let (a, b) = (self.point(start)?, self.point(end)?);
                let d = [b[0] - a[0], b[1] - a[1]];
                let length2 = d[0] * d[0] + d[1] * d[1];
                let t = match length2 > 0.0 {
                    true => (((at[0] - a[0]) * d[0] + (at[1] - a[1]) * d[1]) / length2).clamp(0.0, 1.0),
                    false => 0.0,
                };
                Some([a[0] + d[0] * t, a[1] + d[1] * t])
            }
            Entity::Circle { center, radius } => Some(toward(self.point(center)?, at, radius)),
            Entity::Arc { center, start, end } => {
                let (c, s, e) = (self.point(center)?, self.point(start)?, self.point(end)?);
                let r = self.radius(id)?;
                let angle = |p: [f64; 2]| (p[1] - c[1]).atan2(p[0] - c[0]);
                let sweep = (angle(e) - angle(s)).rem_euclid(std::f64::consts::TAU);
                let along = (angle(at) - angle(s)).rem_euclid(std::f64::consts::TAU);
                let on = toward(c, at, r);
                let ends = [s, toward(c, e, r)];
                let nearer = |p: &[f64; 2]| (p[0] - at[0]).hypot(p[1] - at[1]);
                Some(match along <= sweep {
                    true => on,
                    false => *ends.iter().min_by(|a, b| nearer(a).total_cmp(&nearer(b)))?,
                })
            }
        }
    }
}

/// The point at `radius` from `center` toward `at`.
fn toward(center: [f64; 2], at: [f64; 2], radius: f64) -> [f64; 2] {
    let (dx, dy) = (at[0] - center[0], at[1] - center[1]);
    let length = dx.hypot(dy);
    match length > 0.0 {
        true => [center[0] + dx * radius / length, center[1] + dy * radius / length],
        false => [center[0] + radius, center[1]],
    }
}

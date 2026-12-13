//! What a selection of entities can be constrained by: the geometric
//! constraints that fit it and would hold, and the dimension that measures
//! it at its current size.

use std::f64::consts::TAU;

use super::{Constraint, Entity, EntityId, Sketch};

/// Shorter than this, in millimetres, a line or radius is gone.
const COLLAPSED: f64 = 1e-6;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Point,
    Line,
    Curve,
}

impl Sketch {
    fn kind(&self, id: EntityId) -> Option<Kind> {
        Some(match self.entities.get(&id)? {
            Entity::Point { .. } => Kind::Point,
            Entity::Line { .. } => Kind::Line,
            Entity::Circle { .. } | Entity::Arc { .. } => Kind::Curve,
        })
    }

    /// The geometric constraints that fit `selected` and that the sketch
    /// takes as it is: none that follows from the others or contradicts them.
    pub fn offered(&self, selected: &[EntityId]) -> Vec<Constraint> {
        use Constraint::*;
        let kinds: Option<Vec<Kind>> = selected.iter().map(|&id| self.kind(id)).collect();
        let Some(kinds) = kinds else { return Vec::new() };
        // The selection sorted by kind: points, then lines, then curves.
        let mut by_kind: Vec<(Kind, EntityId)> = kinds.into_iter().zip(selected.iter().copied()).collect();
        by_kind.sort_by_key(|&(kind, _)| kind as u8);
        let candidates = match by_kind[..] {
            [(Kind::Line, l)] => vec![Horizontal(l), Vertical(l)],
            [(Kind::Point, a), (Kind::Point, b)] => vec![Coincident(a, b)],
            [(Kind::Point, p), (Kind::Line, l)] => vec![PointOnLine(p, l), Midpoint(p, l)],
            [(Kind::Point, p), (Kind::Curve, c)] => vec![PointOnCurve(p, c)],
            [(Kind::Line, a), (Kind::Line, b)] => vec![Parallel(a, b), Perpendicular(a, b), Equal(a, b)],
            [(Kind::Line, l), (Kind::Curve, c)] => vec![Tangent { a: l, b: c, inside: false }],
            [(Kind::Curve, a), (Kind::Curve, b)] => {
                vec![self.tangent(a, b), Concentric(a, b), Equal(a, b)]
            }
            [(Kind::Point, a), (Kind::Point, b), (Kind::Line, axis)] => vec![Symmetric { a, b, axis }],
            _ => Vec::new(),
        };
        candidates
            .into_iter()
            .filter(|c| {
                let mut taken = self.clone();
                taken.constrain(c.clone()).is_ok() && !taken.collapsed(selected)
            })
            .collect()
    }

    /// Whether a line of `ids` lost its length or a curve its radius, which
    /// the solver may do to satisfy constraints that contradict each other
    /// otherwise, such as level and upright.
    fn collapsed(&self, ids: &[EntityId]) -> bool {
        ids.iter().any(|&id| match *self.entities.get(&id).expect("a selected entity") {
            Entity::Line { start, end } => match (self.point(start), self.point(end)) {
                (Some(a), Some(b)) => (b[0] - a[0]).hypot(b[1] - a[1]) < COLLAPSED,
                _ => true,
            },
            Entity::Circle { .. } | Entity::Arc { .. } => self.radius(id).is_none_or(|r| r < COLLAPSED),
            Entity::Point { .. } => false,
        })
    }

    /// Two curves tangent the way they lie: one inside the other when its
    /// centre is.
    fn tangent(&self, a: EntityId, b: EntityId) -> Constraint {
        let center = |id| match *self.entities.get(&id)? {
            Entity::Circle { center, .. } | Entity::Arc { center, .. } => self.point(center),
            _ => None,
        };
        let inside = match (center(a), center(b), self.radius(a), self.radius(b)) {
            (Some(p), Some(q), Some(r), Some(s)) => (p[0] - q[0]).hypot(p[1] - q[1]) < r.max(s),
            _ => false,
        };
        Constraint::Tangent { a, b, inside }
    }

    /// The dimension that measures `selected` at its current size: a line's
    /// length, the distance of two points or of a point from a line, a
    /// circle's diameter, an arc's radius, or the angle between two lines.
    pub fn dimension(&self, selected: &[EntityId]) -> Option<Constraint> {
        let point = |id| self.point(id);
        let ends = |id| match *self.entities.get(&id)? {
            Entity::Line { start, end } => Some((point(start)?, point(end)?)),
            _ => None,
        };
        let length = |(a, b): ([f64; 2], [f64; 2])| (b[0] - a[0]).hypot(b[1] - a[1]);
        let mut by_kind: Vec<(Kind, EntityId)> =
            selected.iter().map(|&id| Some((self.kind(id)?, id))).collect::<Option<_>>()?;
        by_kind.sort_by_key(|&(kind, _)| kind as u8);
        let dimension = match by_kind[..] {
            [(Kind::Line, line)] => Constraint::Length { line, value: length(ends(line)?) },
            [(Kind::Point, a), (Kind::Point, b)] => Constraint::Distance { a, b, value: length((point(a)?, point(b)?)) },
            [(Kind::Point, p), (Kind::Line, line)] => {
                let ((a, b), q) = (ends(line)?, point(p)?);
                let cross = (b[0] - a[0]) * (q[1] - a[1]) - (b[1] - a[1]) * (q[0] - a[0]);
                Constraint::LineDistance { point: p, line, value: cross.abs() / length((a, b)) }
            }
            [(Kind::Curve, curve)] => match self.entities.get(&curve)? {
                Entity::Circle { radius, .. } => Constraint::Diameter { curve, value: 2.0 * radius },
                _ => Constraint::Radius { curve, value: self.radius(curve)? },
            },
            [(Kind::Line, a), (Kind::Line, b)] => {
                let direction = |(p, q): ([f64; 2], [f64; 2])| (q[1] - p[1]).atan2(q[0] - p[0]);
                let value = (direction(ends(b)?) - direction(ends(a)?)).rem_euclid(TAU);
                Constraint::Angle { a, b, value }
            }
            _ => return None,
        };
        dimension.fits(self).then_some(dimension)
    }
}

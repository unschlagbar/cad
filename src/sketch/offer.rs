//! What a selection of entities can be constrained by: the geometric
//! constraints that fit it and would hold, the constraint a tool's picks
//! make, and the dimension that measures it at its current size.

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

/// A geometric constraint as a tool applies it: by what it holds, picked
/// one entity after another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConstraintKind {
    Horizontal,
    Vertical,
    /// Two points, or a point on a line or curve.
    Coincident,
    Parallel,
    Perpendicular,
    Tangent,
    Equal,
    Concentric,
    Midpoint,
    Symmetric,
}

/// What picked entities make of a constraint.
#[derive(Clone, Debug, PartialEq)]
pub enum Picked {
    /// Not yet the constraint, but they can become it.
    Partial,
    Complete(Constraint),
    /// They can never be this constraint.
    Wrong,
}

impl ConstraintKind {
    pub const ALL: [Self; 10] = [
        Self::Horizontal,
        Self::Vertical,
        Self::Coincident,
        Self::Parallel,
        Self::Perpendicular,
        Self::Tangent,
        Self::Equal,
        Self::Concentric,
        Self::Midpoint,
        Self::Symmetric,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Horizontal => "Horizontal",
            Self::Vertical => "Vertical",
            Self::Coincident => "Coincident",
            Self::Parallel => "Parallel",
            Self::Perpendicular => "Perpendicular",
            Self::Tangent => "Tangent",
            Self::Equal => "Equal",
            Self::Concentric => "Concentric",
            Self::Midpoint => "Midpoint",
            Self::Symmetric => "Symmetric",
        }
    }

    /// What it holds, as the status line asks for it.
    pub fn takes(self) -> &'static str {
        match self {
            Self::Horizontal | Self::Vertical => "a line",
            Self::Coincident => "two points, or a point and a line or curve",
            Self::Parallel | Self::Perpendicular => "two lines",
            Self::Tangent => "a line and a curve, or two curves",
            Self::Equal => "two lines or two curves",
            Self::Concentric => "two curves",
            Self::Midpoint => "a point and a line",
            Self::Symmetric => "two points and the line between them",
        }
    }

    /// The selections it is made of, each sorted points, lines, curves.
    fn patterns(self) -> &'static [&'static [Kind]] {
        use Kind::*;
        match self {
            Self::Horizontal | Self::Vertical => &[&[Line]],
            Self::Coincident => &[&[Point, Point], &[Point, Line], &[Point, Curve]],
            Self::Parallel | Self::Perpendicular => &[&[Line, Line]],
            Self::Tangent => &[&[Line, Curve], &[Curve, Curve]],
            Self::Equal => &[&[Line, Line], &[Curve, Curve]],
            Self::Concentric => &[&[Curve, Curve]],
            Self::Midpoint => &[&[Point, Line]],
            Self::Symmetric => &[&[Point, Point, Line]],
        }
    }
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
        (ConstraintKind::ALL.into_iter())
            .filter_map(|kind| match self.pick(kind, selected) {
                Picked::Complete(constraint) => Some(constraint),
                _ => None,
            })
            .filter(|c| {
                let mut taken = self.clone();
                taken.constrain(c.clone()).is_ok() && !taken.collapsed(selected)
            })
            .collect()
    }

    /// What `picked` makes of a `kind` constraint, in any order.
    pub fn pick(&self, kind: ConstraintKind, picked: &[EntityId]) -> Picked {
        use Constraint::*;
        let Some(mut by_kind) = picked.iter().map(|&id| Some((self.kind(id)?, id))).collect::<Option<Vec<_>>>() else {
            return Picked::Wrong;
        };
        by_kind.sort_by_key(|&(kind, _)| kind as u8);
        let kinds: Vec<Kind> = by_kind.iter().map(|&(kind, _)| kind).collect();
        let doubled = (1..picked.len()).any(|i| picked[..i].contains(&picked[i]));
        let within = |pattern: &[Kind]| {
            let mut left = pattern.to_vec();
            kinds.iter().all(|k| left.iter().position(|p| p == k).map(|i| left.remove(i)).is_some())
        };
        let patterns = kind.patterns();
        if doubled || !patterns.iter().any(|p| within(p)) {
            return Picked::Wrong;
        }
        if !patterns.iter().any(|p| p.len() == kinds.len()) {
            return Picked::Partial;
        }
        let ids: Vec<EntityId> = by_kind.iter().map(|&(_, id)| id).collect();
        Picked::Complete(match (kind, &kinds[..], &ids[..]) {
            (ConstraintKind::Horizontal, _, &[l]) => Horizontal(l),
            (ConstraintKind::Vertical, _, &[l]) => Vertical(l),
            (ConstraintKind::Coincident, [_, Kind::Point], &[a, b]) => Coincident(a, b),
            (ConstraintKind::Coincident, [_, Kind::Line], &[p, l]) => PointOnLine(p, l),
            (ConstraintKind::Coincident, _, &[p, c]) => PointOnCurve(p, c),
            (ConstraintKind::Parallel, _, &[a, b]) => Parallel(a, b),
            (ConstraintKind::Perpendicular, _, &[a, b]) => Perpendicular(a, b),
            (ConstraintKind::Tangent, [Kind::Line, _], &[l, c]) => Tangent { a: l, b: c, inside: false },
            (ConstraintKind::Tangent, _, &[a, b]) => self.tangent(a, b),
            (ConstraintKind::Equal, _, &[a, b]) => Equal(a, b),
            (ConstraintKind::Concentric, _, &[a, b]) => Concentric(a, b),
            (ConstraintKind::Midpoint, _, &[p, l]) => Midpoint(p, l),
            (ConstraintKind::Symmetric, _, &[a, b, axis]) => Symmetric { a, b, axis },
            _ => return Picked::Partial,
        })
    }

    /// Whether a line of `ids` lost its length or a curve its radius, which
    /// the solver may do to satisfy constraints that contradict each other
    /// otherwise, such as level and upright.
    pub(super) fn collapsed(&self, ids: &[EntityId]) -> bool {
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

    /// How far apart two points or a line's ends lie along the sketch's x
    /// axis, or its y axis where `vertical`, at its current size, the points
    /// in the order that makes it positive; `None` for another selection or
    /// where the two are level along that axis.
    pub fn axis_dimension(&self, selected: &[EntityId], vertical: bool) -> Option<Constraint> {
        let (a, b) = self.span_ends(selected)?;
        let k = usize::from(vertical);
        let offset = self.point(b)?[k] - self.point(a)?[k];
        let (a, b) = if offset < 0.0 { (b, a) } else { (a, b) };
        let dimension = Constraint::AxisDistance { a, b, vertical, value: offset.abs() };
        (offset.abs() > 1e-9 && dimension.fits(self)).then_some(dimension)
    }

    /// The two points `selected` spans: two points, or a line's ends.
    pub fn span_ends(&self, selected: &[EntityId]) -> Option<(EntityId, EntityId)> {
        match *selected {
            [a, b] if self.point(a).is_some() && self.point(b).is_some() => Some((a, b)),
            [line] => match *self.entities.get(&line)? {
                Entity::Line { start, end } => Some((start, end)),
                _ => None,
            },
            _ => None,
        }
    }
}

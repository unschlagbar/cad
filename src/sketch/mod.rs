//! A 2D sketch: points, lines, circles and arcs in a plane, constraints on
//! them, and the solver that keeps the constraints satisfied. Coordinates
//! are millimetres in the sketch's own axes; the origin is a fixed point.
//! Ids are never given out twice, so references to them survive edits.

mod draw;
mod dual;
mod label;
mod offer;
mod placing;
mod reference;
mod solver;

pub use draw::Anchor;
pub use label::Measured;
pub use offer::{ConstraintKind, Picked};
pub use placing::Placing;
pub use reference::Reference;

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use crate::kernel::region::{self, Curve, Region, RegionName};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConstraintId(pub u32);

#[derive(Clone, Debug, PartialEq)]
pub enum Entity {
    Point { at: [f64; 2] },
    Line { start: EntityId, end: EntityId },
    Circle { center: EntityId, radius: f64 },
    /// Counter-clockwise from `start` to `end`, both at the same distance
    /// from `center`.
    Arc { center: EntityId, start: EntityId, end: EntityId },
}

impl Entity {
    /// The points it is built on.
    pub fn points(&self) -> Vec<EntityId> {
        self.clone().points_mut().into_iter().map(|id| *id).collect()
    }

    fn points_mut(&mut self) -> Vec<&mut EntityId> {
        match self {
            Self::Point { .. } => Vec::new(),
            Self::Line { start, end } => vec![start, end],
            Self::Circle { center, .. } => vec![center],
            Self::Arc { center, start, end } => vec![center, start, end],
        }
    }
}

/// What can be picked in a sketch: an entity, a constraint by its mark, or
/// a closed region by its name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Item {
    Entity(EntityId),
    Constraint(ConstraintId),
    Region(RegionName),
}

/// A constraint on entities. Values are millimetres and radians.
#[derive(Clone, Debug, PartialEq)]
pub enum Constraint {
    Coincident(EntityId, EntityId),
    /// A point on a line's infinite extension.
    PointOnLine(EntityId, EntityId),
    /// A point on a circle or an arc's circle.
    PointOnCurve(EntityId, EntityId),
    Horizontal(EntityId),
    Vertical(EntityId),
    Parallel(EntityId, EntityId),
    Perpendicular(EntityId, EntityId),
    /// A line and a curve, or two curves; `inside` for a curve inside the
    /// other, touching it from within.
    Tangent { a: EntityId, b: EntityId, inside: bool },
    Concentric(EntityId, EntityId),
    /// Two lines of equal length, or two curves of equal radius.
    Equal(EntityId, EntityId),
    /// Two points mirrored across a line.
    Symmetric { a: EntityId, b: EntityId, axis: EntityId },
    /// A point in the middle of a line.
    Midpoint(EntityId, EntityId),
    Distance { a: EntityId, b: EntityId, value: f64 },
    /// How far `b` lies from `a` along the sketch's x axis, or its y axis
    /// where `vertical`; signed, so a dimension orders its points to make it
    /// positive.
    AxisDistance { a: EntityId, b: EntityId, vertical: bool, value: f64 },
    /// A point's distance from a line's infinite extension.
    LineDistance { point: EntityId, line: EntityId, value: f64 },
    Length { line: EntityId, value: f64 },
    /// The angle from the first line's direction to the second's,
    /// counter-clockwise.
    Angle { a: EntityId, b: EntityId, value: f64 },
    Radius { curve: EntityId, value: f64 },
    Diameter { curve: EntityId, value: f64 },
}

impl Constraint {
    pub fn entities(&self) -> Vec<EntityId> {
        self.clone().ids_mut().into_iter().map(|id| *id).collect()
    }

    /// Names `to` wherever it names `from`.
    fn rename(&mut self, from: EntityId, to: EntityId) {
        self.ids_mut().into_iter().filter(|id| **id == from).for_each(|id| *id = to);
    }

    fn ids_mut(&mut self) -> Vec<&mut EntityId> {
        use Constraint::*;
        match self {
            Horizontal(a) | Vertical(a) => vec![a],
            Length { line: a, .. } | Radius { curve: a, .. } | Diameter { curve: a, .. } => vec![a],
            Coincident(a, b)
            | PointOnLine(a, b)
            | PointOnCurve(a, b)
            | Parallel(a, b)
            | Perpendicular(a, b)
            | Concentric(a, b)
            | Equal(a, b)
            | Midpoint(a, b)
            | Tangent { a, b, .. }
            | Distance { a, b, .. }
            | AxisDistance { a, b, .. }
            | LineDistance { point: a, line: b, .. }
            | Angle { a, b, .. } => vec![a, b],
            Symmetric { a, b, axis } => vec![a, b, axis],
        }
    }

    pub fn name(&self) -> &'static str {
        use Constraint::*;
        match self {
            Coincident(..) => "Coincident",
            PointOnLine(..) => "On line",
            PointOnCurve(..) => "On curve",
            Horizontal(_) => "Horizontal",
            Vertical(_) => "Vertical",
            Parallel(..) => "Parallel",
            Perpendicular(..) => "Perpendicular",
            Tangent { .. } => "Tangent",
            Concentric(..) => "Concentric",
            Equal(..) => "Equal",
            Symmetric { .. } => "Symmetric",
            Midpoint(..) => "Midpoint",
            Distance { .. } => "Distance",
            AxisDistance { vertical: false, .. } => "Horizontal distance",
            AxisDistance { vertical: true, .. } => "Vertical distance",
            LineDistance { .. } => "Distance to line",
            Length { .. } => "Length",
            Angle { .. } => "Angle",
            Radius { .. } => "Radius",
            Diameter { .. } => "Diameter",
        }
    }

    /// The value of a dimension, `None` for a geometric constraint.
    pub fn value(&self) -> Option<f64> {
        use Constraint::*;
        match *self {
            Distance { value, .. }
            | AxisDistance { value, .. }
            | LineDistance { value, .. }
            | Length { value, .. }
            | Angle { value, .. }
            | Radius { value, .. }
            | Diameter { value, .. } => Some(value),
            _ => None,
        }
    }

    fn set_value(&mut self, to: f64) -> bool {
        use Constraint::*;
        match self {
            Distance { value, .. }
            | AxisDistance { value, .. }
            | LineDistance { value, .. }
            | Length { value, .. }
            | Angle { value, .. }
            | Radius { value, .. }
            | Diameter { value, .. } => {
                *value = to;
                true
            }
            _ => false,
        }
    }

    /// Whether its entities exist and are of the kinds it takes.
    fn fits(&self, sketch: &Sketch) -> bool {
        use Constraint::*;
        let point = |id| matches!(sketch.entities.get(&id), Some(Entity::Point { .. }));
        let line = |id| matches!(sketch.entities.get(&id), Some(Entity::Line { .. }));
        let curve = |id| matches!(sketch.entities.get(&id), Some(Entity::Circle { .. } | Entity::Arc { .. }));
        let distinct = |a: EntityId, b: EntityId| a != b;
        match *self {
            Coincident(a, b) => point(a) && point(b) && distinct(a, b),
            PointOnLine(p, l) => point(p) && line(l),
            PointOnCurve(p, c) => point(p) && curve(c),
            Horizontal(l) | Vertical(l) => line(l),
            Parallel(a, b) | Perpendicular(a, b) => line(a) && line(b) && distinct(a, b),
            Tangent { a, b, .. } => (line(a) || curve(a)) && curve(b) && distinct(a, b),
            Concentric(a, b) => curve(a) && curve(b) && distinct(a, b),
            Equal(a, b) => ((line(a) && line(b)) || (curve(a) && curve(b))) && distinct(a, b),
            Symmetric { a, b, axis } => point(a) && point(b) && line(axis) && distinct(a, b),
            Midpoint(p, l) => point(p) && line(l),
            Distance { a, b, value } => point(a) && point(b) && distinct(a, b) && value > 0.0,
            AxisDistance { a, b, value, .. } => point(a) && point(b) && distinct(a, b) && value > 0.0,
            LineDistance { point: p, line: l, value } => point(p) && line(l) && value >= 0.0,
            Length { line: l, value } => line(l) && value > 0.0,
            Angle { a, b, value } => line(a) && line(b) && distinct(a, b) && value.is_finite(),
            Radius { curve: c, value } | Diameter { curve: c, value } => curve(c) && value > 0.0,
        }
    }
}

/// Why a constraint or a value was not taken; the sketch is left as it was.
#[derive(Clone, Debug, PartialEq)]
pub enum Refused {
    /// Missing entities, entities of the wrong kind, or a value out of range.
    Invalid,
    /// It already follows from these constraints.
    Redundant(Vec<ConstraintId>),
    /// It contradicts these constraints.
    Conflicting(Vec<ConstraintId>),
    /// No solution was found from the current positions.
    Unsolved,
}

/// What can still move.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Freedom {
    /// Degrees of freedom left.
    pub free: usize,
    /// Entities that can still move; every other one is fully defined.
    pub moving: BTreeSet<EntityId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sketch {
    entities: BTreeMap<EntityId, Entity>,
    constraints: BTreeMap<ConstraintId, Constraint>,
    /// Where dimensions' labels were placed, each in its dimension's frame.
    labels: BTreeMap<ConstraintId, [f64; 2]>,
    /// Entities placed from outside, which the solver never moves.
    references: BTreeSet<EntityId>,
    /// Curves that guide the others but bound no region.
    construction: BTreeSet<EntityId>,
    next_entity: u32,
    next_constraint: u32,
}

impl Default for Sketch {
    fn default() -> Self {
        Self::new()
    }
}

impl Sketch {
    /// The fixed point at the sketch's origin.
    pub const ORIGIN: EntityId = EntityId(0);

    pub fn new() -> Self {
        Self {
            entities: BTreeMap::from([(Self::ORIGIN, Entity::Point { at: [0.0, 0.0] })]),
            constraints: BTreeMap::new(),
            labels: BTreeMap::new(),
            references: BTreeSet::new(),
            construction: BTreeSet::new(),
            next_entity: 1,
            next_constraint: 0,
        }
    }

    /// A sketch as it was saved: its entities and constraints with their
    /// ids, and the next ids it gives out. Fails, saying why, unless it
    /// could have been built: the origin where it belongs, curves on points
    /// of the sketch, finite positions and radii, constraints that fit.
    pub fn restore(
        entities: Vec<(EntityId, Entity)>,
        constraints: Vec<(ConstraintId, Constraint)>,
        labels: Vec<(ConstraintId, [f64; 2])>,
        references: Vec<EntityId>,
        construction: Vec<EntityId>,
        next_entity: u32,
        next_constraint: u32,
    ) -> Result<Self, &'static str> {
        let sketch = Self {
            entities: entities.into_iter().collect(),
            constraints: constraints.into_iter().collect(),
            labels: labels.into_iter().collect(),
            references: references.into_iter().collect(),
            construction: construction.into_iter().collect(),
            next_entity,
            next_constraint,
        };
        if sketch.entities.get(&Self::ORIGIN) != Some(&Entity::Point { at: [0.0, 0.0] }) {
            return Err("a sketch without its origin");
        }
        let past = |last: Option<u32>, next: u32| last.is_some_and(|id| id >= next);
        if past(sketch.entities.keys().last().map(|id| id.0), next_entity)
            || past(sketch.constraints.keys().last().map(|id| id.0), next_constraint)
        {
            return Err("a sketch's ids");
        }
        let fine = |(_, entity): (&EntityId, &Entity)| match *entity {
            Entity::Point { at } => at.iter().all(|x| x.is_finite()),
            Entity::Line { start, end } => start != end && sketch.is_point(start) && sketch.is_point(end),
            Entity::Circle { center, radius } => sketch.is_point(center) && radius.is_finite() && radius > 0.0,
            Entity::Arc { center, start, end } => {
                center != start && center != end && start != end && [center, start, end].iter().all(|&p| sketch.is_point(p))
            }
        };
        if !sketch.entities.iter().all(fine) {
            return Err("a sketch's entities");
        }
        if !sketch.constraints.values().all(|c| c.fits(&sketch)) {
            return Err("a sketch's constraints");
        }
        let dimension = |id| sketch.constraints.get(id).is_some_and(|c: &Constraint| c.value().is_some());
        if !sketch.labels.iter().all(|(id, at)| dimension(id) && at.iter().all(|x| x.is_finite())) {
            return Err("a sketch's labels");
        }
        let placed = |id: &EntityId| matches!(sketch.entities.get(id), Some(Entity::Point { .. } | Entity::Line { .. } | Entity::Circle { .. }));
        if !sketch.references.iter().all(placed) || sketch.references.contains(&Self::ORIGIN) {
            return Err("a sketch's references");
        }
        if !sketch.construction.iter().all(|&id| sketch.is_own_curve(id)) {
            return Err("a sketch's construction curves");
        }
        Ok(sketch)
    }

    /// The ids the next entity and constraint get.
    pub fn next_ids(&self) -> (u32, u32) {
        (self.next_entity, self.next_constraint)
    }

    pub fn entity(&self, id: EntityId) -> Option<&Entity> {
        self.entities.get(&id)
    }

    pub fn entities(&self) -> impl Iterator<Item = (EntityId, &Entity)> {
        self.entities.iter().map(|(&id, e)| (id, e))
    }

    pub fn constraint(&self, id: ConstraintId) -> Option<&Constraint> {
        self.constraints.get(&id)
    }

    pub fn constraints(&self) -> impl Iterator<Item = (ConstraintId, &Constraint)> {
        self.constraints.iter().map(|(&id, c)| (id, c))
    }

    pub fn point(&self, id: EntityId) -> Option<[f64; 2]> {
        match self.entities.get(&id) {
            Some(Entity::Point { at }) => Some(*at),
            _ => None,
        }
    }

    /// A circle's radius, or the distance of an arc's start from its centre.
    pub fn radius(&self, id: EntityId) -> Option<f64> {
        match *self.entities.get(&id)? {
            Entity::Circle { radius, .. } => Some(radius),
            Entity::Arc { center, start, .. } => {
                let (c, s) = (self.point(center)?, self.point(start)?);
                Some((s[0] - c[0]).hypot(s[1] - c[1]))
            }
            _ => None,
        }
    }

    pub fn add_point(&mut self, at: [f64; 2]) -> EntityId {
        self.add(Entity::Point { at })
    }

    /// A line between two points of the sketch.
    pub fn add_line(&mut self, start: EntityId, end: EntityId) -> Option<EntityId> {
        (self.is_point(start) && self.is_point(end) && start != end).then(|| self.add(Entity::Line { start, end }))
    }

    pub fn add_circle(&mut self, center: EntityId, radius: f64) -> Option<EntityId> {
        (self.is_point(center) && radius > 0.0).then(|| self.add(Entity::Circle { center, radius }))
    }

    /// An arc around `center` from `start` to `end`, counter-clockwise; `end`
    /// is moved along its direction from the centre onto the circle through
    /// `start`, unless it is fixed.
    pub fn add_arc(&mut self, center: EntityId, start: EntityId, end: EntityId) -> Option<EntityId> {
        let distinct = center != start && center != end && start != end;
        let [c, s, e] = [center, start, end].map(|id| self.point(id));
        let (Some(c), Some(s), Some(e)) = (c, s, e) else {
            return None;
        };
        let r = (s[0] - c[0]).hypot(s[1] - c[1]);
        let d = (e[0] - c[0]).hypot(e[1] - c[1]);
        if !distinct || r == 0.0 || d == 0.0 {
            return None;
        }
        if end != Self::ORIGIN {
            let at = [c[0] + (e[0] - c[0]) * r / d, c[1] + (e[1] - c[1]) * r / d];
            self.entities.insert(end, Entity::Point { at });
        }
        Some(self.add(Entity::Arc { center, start, end }))
    }

    /// Adds a constraint and solves the sketch, or refuses it and leaves
    /// the sketch as it was. It replaces the constraints it implies and
    /// that do not imply it.
    pub fn constrain(&mut self, constraint: Constraint) -> Result<ConstraintId, Refused> {
        if !constraint.fits(self) {
            return Err(Refused::Invalid);
        }
        let id = ConstraintId(self.next_constraint);
        let (before, kept) = (self.entities.clone(), self.constraints.clone());
        self.constraints.insert(id, constraint);
        let mut settled = self.settle(id, &before);
        if let Err(Refused::Redundant(_)) = settled {
            let implied = solver::implied(self, id);
            if !implied.is_empty() {
                self.constraints.retain(|c, _| !implied.contains(c));
                settled = self.settle(id, &before);
            }
        }
        match settled {
            Ok(()) => {
                self.next_constraint += 1;
                self.labels.retain(|c, _| self.constraints.contains_key(c));
                Ok(id)
            }
            Err(refused) => {
                self.constraints = kept;
                self.entities = before;
                Err(refused)
            }
        }
    }

    /// Changes a dimension's value and solves the sketch, or refuses it and
    /// leaves the sketch as it was.
    pub fn set_value(&mut self, id: ConstraintId, value: f64) -> Result<(), Refused> {
        let Some(old) = self.constraints.get(&id).cloned() else {
            return Err(Refused::Invalid);
        };
        let mut changed = old.clone();
        if !changed.set_value(value) || !changed.fits(self) {
            return Err(Refused::Invalid);
        }
        let before = self.entities.clone();
        self.constraints.insert(id, changed);
        self.settle(id, &before).inspect_err(|_| {
            self.constraints.insert(id, old);
            self.entities = before.clone();
        })
    }

    /// Moves a point toward `to` as far as the constraints let it, moving
    /// the rest of the sketch as little as they need. False when nothing
    /// moved: the point is fixed, or no solution was found.
    pub fn drag(&mut self, point: EntityId, to: [f64; 2]) -> bool {
        if !self.is_point(point) || self.fixed_points().contains(&point) {
            return false;
        }
        let before = self.entities.clone();
        for held in [Some(point), None] {
            self.entities.insert(point, Entity::Point { at: to });
            if solver::solve(self, held) {
                return true;
            }
            self.entities = before.clone();
        }
        false
    }

    /// Makes `point` one with `into`: every curve and constraint on `point`
    /// takes `into`, and constraints that then name one point twice go.
    /// Refused, leaving the sketch as it was, where `point` is fixed, the
    /// two cannot coincide, or a curve would collapse or double another.
    pub fn join(&mut self, point: EntityId, into: EntityId) -> Result<(), Refused> {
        if point == into || !self.is_point(into) || self.is_fixed(point) {
            return Err(Refused::Invalid);
        }
        let kept = self.clone();
        let coincident = match self.constrain(Constraint::Coincident(point, into)) {
            Ok(id) => Some(id),
            Err(Refused::Redundant(_)) => None,
            Err(refused) => return Err(refused),
        };
        if let Some(id) = coincident {
            self.constraints.remove(&id);
        }
        for entity in self.entities.values_mut() {
            entity.points_mut().into_iter().filter(|id| **id == point).for_each(|id| *id = into);
        }
        self.entities.remove(&point);
        let on: Vec<EntityId> = self.entities.iter().filter(|(_, e)| e.points().contains(&into)).map(|(&id, _)| id).collect();
        let shared = on.iter().any(|id| {
            let points = self.entities[id].points();
            (1..points.len()).any(|i| points[..i].contains(&points[i]))
        });
        let doubled = on.iter().any(|a| self.entities.iter().any(|(b, e)| a != b && *e == self.entities[a]));
        if shared || doubled || self.collapsed(&on) {
            *self = kept;
            return Err(Refused::Invalid);
        }
        for constraint in self.constraints.values_mut() {
            constraint.rename(point, into);
        }
        let unfit: Vec<ConstraintId> = self.constraints.iter().filter(|(_, c)| !c.fits(self)).map(|(&id, _)| id).collect();
        self.constraints.retain(|id, _| !unfit.contains(id));
        self.labels.retain(|c, _| self.constraints.contains_key(c));
        Ok(())
    }

    /// The ends of `curve` (a line's or an arc's) that are joined to one of
    /// `others`, or, where `others` is empty, to any other curve: a point
    /// they share, or one coincident with one of theirs.
    pub fn joined_ends(&self, curve: EntityId, others: &[EntityId]) -> Vec<EntityId> {
        let ends = match self.entities.get(&curve) {
            Some(&Entity::Line { start, end } | &Entity::Arc { start, end, .. }) => vec![start, end],
            _ => return Vec::new(),
        };
        let other_points: BTreeSet<EntityId> = (self.entities.iter())
            .filter(|&(&id, _)| id != curve && (others.is_empty() || others.contains(&id)))
            .flat_map(|(_, e)| e.points())
            .collect();
        let coincident = |p: EntityId| {
            self.constraints.values().any(|c| match *c {
                Constraint::Coincident(a, b) => (a == p && other_points.contains(&b)) || (b == p && other_points.contains(&a)),
                _ => false,
            })
        };
        ends.into_iter().filter(|&p| other_points.contains(&p) || coincident(p)).collect()
    }

    /// Takes `curve` off its joined end `end`: the curve gets a point of its
    /// own there, or, where only Coincident constraints join it, those go.
    /// The constraints on a shared point stay with the curves that keep it.
    /// The point the curve now ends in; `None` for anything but a joined end
    /// of one of the sketch's own curves.
    pub fn detach(&mut self, curve: EntityId, end: EntityId) -> Option<EntityId> {
        if self.is_reference(curve) || !self.joined_ends(curve, &[]).contains(&end) {
            return None;
        }
        let shared = self.entities.iter().any(|(&id, e)| id != curve && e.points().contains(&end));
        if !shared {
            self.constraints.retain(|_, c| !matches!(*c, Constraint::Coincident(a, b) if a == end || b == end));
            self.labels.retain(|c, _| self.constraints.contains_key(c));
            return Some(end);
        }
        let point = self.add_point(self.point(end)?);
        let entity = self.entities.get_mut(&curve)?;
        entity.points_mut().into_iter().filter(|id| **id == end).for_each(|id| *id = point);
        Some(point)
    }

    /// Removes entities, the curves on removed points, the points only
    /// removed curves were on, and the constraints on any of them. The
    /// origin stays.
    pub fn remove(&mut self, ids: &[EntityId]) {
        let mut gone: BTreeSet<EntityId> = ids.iter().copied().filter(|&id| id != Self::ORIGIN).collect();
        let curves: Vec<(EntityId, Vec<EntityId>)> =
            self.entities.iter().map(|(&id, e)| (id, e.points())).filter(|(_, p)| !p.is_empty()).collect();
        for (id, points) in &curves {
            if points.iter().any(|p| gone.contains(p)) {
                gone.insert(*id);
            }
        }
        let used_by_kept = |p: &EntityId| curves.iter().any(|(id, points)| !gone.contains(id) && points.contains(p));
        let orphans: Vec<EntityId> = (curves.iter())
            .filter(|(id, _)| gone.contains(id))
            .flat_map(|(_, points)| points.iter().copied())
            .filter(|p| *p != Self::ORIGIN && !used_by_kept(p))
            .collect();
        gone.extend(orphans);
        self.entities.retain(|id, _| !gone.contains(id));
        self.constraints.retain(|_, c| c.entities().iter().all(|e| !gone.contains(e)));
        self.labels.retain(|id, _| self.constraints.contains_key(id));
        self.references.retain(|id| self.entities.contains_key(id));
        self.construction.retain(|id| self.entities.contains_key(id));
    }

    pub fn is_construction(&self, id: EntityId) -> bool {
        self.construction.contains(&id)
    }

    pub fn construction(&self) -> impl Iterator<Item = EntityId> {
        self.construction.iter().copied()
    }

    /// Whether `id` is a line, circle or arc that is not a reference.
    fn is_own_curve(&self, id: EntityId) -> bool {
        let curve = matches!(self.entities.get(&id), Some(Entity::Line { .. } | Entity::Circle { .. } | Entity::Arc { .. }));
        curve && !self.references.contains(&id)
    }

    /// Makes the curves among `ids` construction, or all of them back when
    /// all are already; false when `ids` holds no curve of the sketch's own.
    pub fn toggle_construction(&mut self, ids: &[EntityId]) -> bool {
        let curves: Vec<EntityId> = ids.iter().copied().filter(|&id| self.is_own_curve(id)).collect();
        if curves.is_empty() {
            return false;
        }
        if curves.iter().all(|id| self.construction.contains(id)) {
            self.construction.retain(|id| !curves.contains(id));
        } else {
            self.construction.extend(curves);
        }
        true
    }

    /// Removes constraints; what they held keeps its place.
    pub fn unconstrain(&mut self, ids: &[ConstraintId]) {
        self.constraints.retain(|id, _| !ids.contains(id));
        self.labels.retain(|id, _| !ids.contains(id));
    }

    /// The box around its own geometry, lower and upper corner: its points
    /// and curves, without the origin and references; `None` for none.
    pub fn bounds(&self) -> Option<[[f64; 2]; 2]> {
        let mut bounds: Option<[[f64; 2]; 2]> = None;
        let mut add = |p: [f64; 2]| {
            let [lo, hi] = bounds.get_or_insert([p, p]);
            *lo = [lo[0].min(p[0]), lo[1].min(p[1])];
            *hi = [hi[0].max(p[0]), hi[1].max(p[1])];
        };
        let own = |id: &EntityId| *id != Self::ORIGIN && !self.is_fixed(*id);
        for (&id, entity) in self.entities.iter().filter(|(id, _)| own(id) && !self.references.contains(id)) {
            match (entity, self.curve(id)) {
                (Entity::Point { at }, _) => add(*at),
                (_, Some(Curve::Circle { center, radius })) => {
                    add([center[0] - radius, center[1] - radius]);
                    add([center[0] + radius, center[1] + radius]);
                }
                (_, Some(Curve::Arc { center, radius, start, sweep })) => {
                    // Its ends, and where it passes an axis of its circle.
                    let at = |angle: f64| [center[0] + radius * angle.cos(), center[1] + radius * angle.sin()];
                    add(at(start));
                    add(at(start + sweep));
                    for quarter in 0..4 {
                        let angle = quarter as f64 * TAU / 4.0;
                        if (angle - start).rem_euclid(TAU) <= sweep {
                            add(at(angle));
                        }
                    }
                }
                _ => {}
            }
        }
        bounds
    }

    /// The closed regions its curves bound, references and construction
    /// curves left out; a piece's tag is its curve's id.
    pub fn profiles(&self) -> Vec<Region> {
        let curves: Vec<(u32, Curve)> = (self.entities.keys())
            .filter(|id| !self.references.contains(id) && !self.construction.contains(id))
            .filter_map(|&id| Some((id.0, self.curve(id)?)))
            .collect();
        region::regions(&curves)
    }

    /// A line, circle or arc at its current position.
    fn curve(&self, id: EntityId) -> Option<Curve> {
        match *self.entities.get(&id)? {
            Entity::Point { .. } => None,
            Entity::Line { start, end } => Some(Curve::Line { from: self.point(start)?, to: self.point(end)? }),
            Entity::Circle { center, radius } => Some(Curve::Circle { center: self.point(center)?, radius }),
            Entity::Arc { center, start, end } => {
                let [c, s, e] = [center, start, end].map(|p| self.point(p));
                let (c, s, e) = (c?, s?, e?);
                let from = (s[1] - c[1]).atan2(s[0] - c[0]);
                let sweep = ((e[1] - c[1]).atan2(e[0] - c[0]) - from).rem_euclid(TAU);
                let radius = self.radius(id)?;
                (sweep > 0.0).then_some(Curve::Arc { center: c, radius, start: from, sweep })
            }
        }
    }

    /// What can still move, at the current positions.
    pub fn freedom(&self) -> Freedom {
        solver::freedom(self)
    }

    fn add(&mut self, entity: Entity) -> EntityId {
        let id = EntityId(self.next_entity);
        self.next_entity += 1;
        self.entities.insert(id, entity);
        id
    }

    fn is_point(&self, id: EntityId) -> bool {
        self.point(id).is_some()
    }

    /// Solves after constraint `id` was added or changed, from the
    /// positions `before`.
    fn settle(&mut self, id: ConstraintId, before: &BTreeMap<EntityId, Entity>) -> Result<(), Refused> {
        if solver::solve(self, None) {
            return match solver::dependence(self, id) {
                Some(on) => Err(Refused::Redundant(on)),
                None => Ok(()),
            };
        }
        self.entities = before.clone();
        match solver::dependence(self, id) {
            Some(on) => Err(Refused::Conflicting(on)),
            None => Err(Refused::Unsolved),
        }
    }
}

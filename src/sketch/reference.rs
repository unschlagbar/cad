//! References: points, lines and circles placed from outside the sketch
//! (where the model meets its plane), which the solver never moves. A
//! reference line runs through two points of its own, its handles, which
//! nothing snaps to; a reference circle's centre is a point like any other.
//! References bound no region.

use std::collections::BTreeSet;

use super::{Entity, EntityId, Sketch, solver};

/// A reference's geometry, in the sketch's coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reference {
    Point([f64; 2]),
    /// The infinite line through two points.
    Line([f64; 2], [f64; 2]),
    Circle { center: [f64; 2], radius: f64 },
}

impl Sketch {
    pub fn add_reference(&mut self, reference: Reference) -> EntityId {
        let id = match reference {
            Reference::Point(at) => self.add_point(at),
            Reference::Line(a, b) => {
                let (a, b) = (self.add_point(a), self.add_point(b));
                self.add(Entity::Line { start: a, end: b })
            }
            Reference::Circle { center, radius } => {
                let center = self.add_point(center);
                self.add(Entity::Circle { center, radius })
            }
        };
        self.references.insert(id);
        id
    }

    pub fn reference(&self, id: EntityId) -> Option<Reference> {
        if !self.references.contains(&id) {
            return None;
        }
        Some(match *self.entity(id)? {
            Entity::Point { at } => Reference::Point(at),
            Entity::Line { start, end } => Reference::Line(self.point(start)?, self.point(end)?),
            Entity::Circle { center, radius } => Reference::Circle { center: self.point(center)?, radius },
            Entity::Arc { .. } => return None,
        })
    }

    pub fn references(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.references.iter().copied()
    }

    pub fn is_reference(&self, id: EntityId) -> bool {
        self.references.contains(&id)
    }

    /// Moves a reference to `to`, of its own kind; nothing else moves until
    /// the sketch is solved. False for another kind or no reference.
    pub fn place_reference(&mut self, id: EntityId, to: Reference) -> bool {
        let points = match (self.reference(id), to) {
            (Some(Reference::Point(_)), Reference::Point(at)) => vec![(id, at)],
            (Some(Reference::Line(..)), Reference::Line(a, b)) => {
                let Some(&Entity::Line { start, end }) = self.entity(id) else { return false };
                vec![(start, a), (end, b)]
            }
            (Some(Reference::Circle { .. }), Reference::Circle { center, radius }) => {
                let Some(Entity::Circle { center: c, radius: r }) = self.entities.get_mut(&id) else { return false };
                *r = radius;
                vec![(*c, center)]
            }
            _ => return false,
        };
        for (point, at) in points {
            self.entities.insert(point, Entity::Point { at });
        }
        true
    }

    /// The points the solver never moves: the origin, reference points, and
    /// the points of reference curves.
    pub(super) fn fixed_points(&self) -> BTreeSet<EntityId> {
        let mut fixed = BTreeSet::from([Self::ORIGIN]);
        for &id in &self.references {
            match self.entity(id) {
                Some(Entity::Point { .. }) => {
                    fixed.insert(id);
                }
                Some(entity) => fixed.extend(entity.points()),
                None => {}
            }
        }
        fixed
    }

    /// Whether a point is a reference line's handle, which nothing snaps to.
    pub fn is_handle(&self, point: EntityId) -> bool {
        (self.references.iter()).any(|&id| matches!(*self.entity(id).unwrap(), Entity::Line { start, end } if start == point || end == point))
    }

    /// Solves the sketch from where it is, after its references moved;
    /// false, moving nothing, when it cannot follow them.
    pub fn solve(&mut self) -> bool {
        solver::solve(self, None)
    }

    /// The constraints that do not hold, as where a sketch could not follow
    /// its references.
    pub fn unsatisfied(&self) -> Vec<super::ConstraintId> {
        solver::unsatisfied(self)
    }

    /// Whether a point never moves: the origin, a reference point, or a
    /// point of a reference curve.
    pub fn is_fixed(&self, point: EntityId) -> bool {
        self.fixed_points().contains(&point)
    }

    /// Removes the references nothing uses.
    pub fn prune_references(&mut self) {
        let unused = self.unused_references();
        self.remove(&unused);
    }

    /// The references nothing uses: no constraint names them or their
    /// points, and no other curve is built on them.
    pub fn unused_references(&self) -> Vec<EntityId> {
        let mut used = BTreeSet::new();
        for constraint in self.constraints.values() {
            used.extend(constraint.entities());
        }
        for (id, entity) in &self.entities {
            if !self.references.contains(id) {
                used.extend(entity.points());
            }
        }
        (self.references.iter().copied())
            .filter(|&id| !used.contains(&id) && !self.entities[&id].points().iter().any(|p| used.contains(p)))
            .collect()
    }
}

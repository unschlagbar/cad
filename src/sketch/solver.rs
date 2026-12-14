//! Solves a sketch's constraints by damped Newton steps of least norm
//! (Levenberg-Marquardt), so a sketch with freedom left moves as little as
//! it can, and finds what is still free and which constraints depend on
//! others from the rank of the constraints' Jacobian.

use std::collections::BTreeMap;

use super::dual::{Dual, SLOTS};
use super::{Constraint, ConstraintId, Entity, EntityId, Freedom, Sketch};
use crate::math::linear::{Added, RowBasis, SparseRows, solve_damped};

/// Residuals below this count as satisfied: millimetres, or radians.
const TOLERANCE: f64 = 1e-9;
const MAX_ITERATIONS: usize = 100;
/// A row counts as dependent when less than this share of it lies outside
/// the rows before it.
const DEPENDENT: f64 = 1e-7;
/// An unknown counts as free when more than this share of its direction
/// lies outside the constraints' rows.
const FREE: f64 = 1e-7;

/// Where each unknown lives: a point's x (y follows) or a circle's radius.
struct Layout {
    points: BTreeMap<EntityId, usize>,
    radii: BTreeMap<EntityId, usize>,
    count: usize,
}

/// Whose residuals a row holds.
#[derive(Clone, Copy, PartialEq)]
enum Owner {
    /// An arc's end on its circle.
    Arc,
    Constraint(ConstraintId),
}

impl Layout {
    /// Every point but the fixed ones and `held`, every circle's radius
    /// but references'.
    fn new(sketch: &Sketch, held: Option<EntityId>) -> Self {
        let (mut points, mut radii, mut count) = (BTreeMap::new(), BTreeMap::new(), 0);
        let fixed = sketch.fixed_points();
        for (&id, entity) in &sketch.entities {
            match entity {
                Entity::Point { .. } if !fixed.contains(&id) && Some(id) != held => {
                    points.insert(id, count);
                    count += 2;
                }
                Entity::Circle { .. } if !sketch.is_reference(id) => {
                    radii.insert(id, count);
                    count += 1;
                }
                _ => {}
            }
        }
        Self { points, radii, count }
    }

    fn read(&self, sketch: &Sketch) -> Vec<f64> {
        let mut x = vec![0.0; self.count];
        for (id, &i) in &self.points {
            let at = sketch.point(*id).unwrap();
            x[i..i + 2].copy_from_slice(&at);
        }
        for (id, &i) in &self.radii {
            x[i] = sketch.radius(*id).unwrap();
        }
        x
    }

    fn write(&self, sketch: &mut Sketch, x: &[f64]) {
        for (&id, &i) in &self.points {
            sketch.entities.insert(id, Entity::Point { at: [x[i], x[i + 1]] });
        }
        for (&id, &i) in &self.radii {
            if let Some(Entity::Circle { radius, .. }) = sketch.entities.get_mut(&id) {
                *radius = x[i];
            }
        }
    }
}

/// Reads one constraint's unknowns as duals, giving each its own slot.
struct Local<'a> {
    sketch: &'a Sketch,
    layout: &'a Layout,
    x: &'a [f64],
    slots: [usize; SLOTS],
    used: usize,
}

type P = [Dual; 2];

impl<'a> Local<'a> {
    fn new(sketch: &'a Sketch, layout: &'a Layout, x: &'a [f64]) -> Self {
        Self {
            sketch,
            layout,
            x,
            slots: [0; SLOTS],
            used: 0,
        }
    }

    fn unknown(&mut self, index: usize) -> Dual {
        let slot = match self.slots[..self.used].iter().position(|&s| s == index) {
            Some(slot) => slot,
            None => {
                assert!(self.used < SLOTS, "a constraint reads more than {SLOTS} unknowns");
                self.slots[self.used] = index;
                self.used += 1;
                self.used - 1
            }
        };
        Dual::variable(self.x[index], slot)
    }

    fn point(&mut self, id: EntityId) -> P {
        match self.layout.points.get(&id) {
            Some(&i) => [self.unknown(i), self.unknown(i + 1)],
            None => self.sketch.point(id).unwrap().map(Dual::constant),
        }
    }

    fn line(&mut self, id: EntityId) -> [P; 2] {
        let Some(&Entity::Line { start, end }) = self.sketch.entity(id) else {
            unreachable!("constraints are checked to fit")
        };
        [self.point(start), self.point(end)]
    }

    fn center(&mut self, id: EntityId) -> P {
        match *self.sketch.entity(id).unwrap() {
            Entity::Circle { center, .. } | Entity::Arc { center, .. } => self.point(center),
            _ => unreachable!("constraints are checked to fit"),
        }
    }

    fn radius(&mut self, id: EntityId) -> Dual {
        match *self.sketch.entity(id).unwrap() {
            Entity::Circle { radius, .. } => match self.layout.radii.get(&id) {
                Some(&i) => self.unknown(i),
                None => Dual::constant(radius),
            },
            Entity::Arc { center, start, .. } => {
                let (c, s) = (self.point(center), self.point(start));
                length(sub(s, c))
            }
            _ => unreachable!("constraints are checked to fit"),
        }
    }

    /// Adds a residual, and its gradient as a row of `j`.
    fn emit(&self, residual: Dual, r: &mut Vec<f64>, j: &mut SparseRows) {
        r.push(residual.value);
        j.push_row(self.slots[..self.used].iter().enumerate().map(|(slot, &index)| (index, residual.grad[slot])));
    }
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}

fn cross(a: P, b: P) -> Dual {
    a[0] * b[1] - a[1] * b[0]
}

fn dot(a: P, b: P) -> Dual {
    a[0] * b[0] + a[1] * b[1]
}

fn length(a: P) -> Dual {
    dot(a, a).sqrt()
}

impl Constraint {
    fn rows(&self) -> usize {
        match self {
            Self::Coincident(..) | Self::Concentric(..) | Self::Symmetric { .. } | Self::Midpoint(..) => 2,
            _ => 1,
        }
    }

    fn residuals(&self, local: &mut Local) -> [Dual; 2] {
        use Constraint::*;
        let zero = Dual::constant(0.0);
        let curve_or_line = |local: &Local, id| matches!(local.sketch.entity(id), Some(Entity::Line { .. }));
        match *self {
            Coincident(a, b) => {
                let d = sub(local.point(a), local.point(b));
                [d[0], d[1]]
            }
            PointOnLine(p, l) => {
                let ([a, b], p) = (local.line(l), local.point(p));
                [cross(sub(b, a), sub(p, a)) / length(sub(b, a)), zero]
            }
            PointOnCurve(p, c) => {
                let (p, center, r) = (local.point(p), local.center(c), local.radius(c));
                [length(sub(p, center)) - r, zero]
            }
            Horizontal(l) => {
                let [a, b] = local.line(l);
                [b[1] - a[1], zero]
            }
            Vertical(l) => {
                let [a, b] = local.line(l);
                [b[0] - a[0], zero]
            }
            Parallel(l, m) | Perpendicular(l, m) => {
                let ([a, b], [c, d]) = (local.line(l), local.line(m));
                let (u, v) = (sub(b, a), sub(d, c));
                let measure = if matches!(self, Parallel(..)) { cross(u, v) } else { dot(u, v) };
                [measure / (length(u) * length(v)), zero]
            }
            Tangent { a, b, inside } => {
                let (center, r) = (local.center(b), local.radius(b));
                if curve_or_line(local, a) {
                    let [p, q] = local.line(a);
                    [(cross(sub(q, p), sub(center, p)) / length(sub(q, p))).abs() - r, zero]
                } else {
                    let (other, s) = (local.center(a), local.radius(a));
                    let apart = length(sub(center, other));
                    [if inside { apart - (r - s).abs() } else { apart - (r + s) }, zero]
                }
            }
            Concentric(a, b) => {
                let d = sub(local.center(a), local.center(b));
                [d[0], d[1]]
            }
            Equal(a, b) => {
                if curve_or_line(local, a) {
                    let ([p, q], [s, t]) = (local.line(a), local.line(b));
                    [length(sub(q, p)) - length(sub(t, s)), zero]
                } else {
                    [local.radius(a) - local.radius(b), zero]
                }
            }
            Symmetric { a, b, axis } => {
                let ([p, q], a, b) = (local.line(axis), local.point(a), local.point(b));
                let (along, mid) = (sub(q, p), [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]);
                let n = length(along);
                [cross(along, sub(mid, p)) / n, dot(along, sub(b, a)) / n]
            }
            Midpoint(m, l) => {
                let ([a, b], m) = (local.line(l), local.point(m));
                [m[0] - (a[0] + b[0]) * 0.5, m[1] - (a[1] + b[1]) * 0.5]
            }
            Distance { a, b, value } => [length(sub(local.point(a), local.point(b))) - Dual::constant(value), zero],
            AxisDistance { a, b, vertical, value } => {
                let k = usize::from(vertical);
                [local.point(b)[k] - local.point(a)[k] - Dual::constant(value), zero]
            }
            LineDistance { point, line, value } => {
                let ([a, b], p) = (local.line(line), local.point(point));
                [(cross(sub(b, a), sub(p, a)) / length(sub(b, a))).abs() - Dual::constant(value), zero]
            }
            Length { line, value } => {
                let [a, b] = local.line(line);
                [length(sub(b, a)) - Dual::constant(value), zero]
            }
            Angle { a, b, value } => {
                let ([p, q], [s, t]) = (local.line(a), local.line(b));
                let (u, v) = (sub(q, p), sub(t, s));
                // sin(φ - value), φ the angle from u to v.
                let turned = cross(u, v) * value.cos() - dot(u, v) * value.sin();
                [turned / (length(u) * length(v)), zero]
            }
            Radius { curve, value } => [local.radius(curve) - Dual::constant(value), zero],
            Diameter { curve, value } => [local.radius(curve) * 2.0 - Dual::constant(value), zero],
        }
    }
}

/// The residuals and their Jacobian at `x`, with each row's owner: arcs'
/// rows first, then the constraints in the order of their ids.
fn evaluate(sketch: &Sketch, layout: &Layout, x: &[f64]) -> (Vec<f64>, SparseRows, Vec<Owner>) {
    let mut owners = Vec::new();
    for entity in sketch.entities.values() {
        if matches!(entity, Entity::Arc { .. }) {
            owners.push(Owner::Arc);
        }
    }
    for (&id, constraint) in &sketch.constraints {
        owners.extend(std::iter::repeat_n(Owner::Constraint(id), constraint.rows()));
    }
    let mut r = Vec::with_capacity(owners.len());
    let mut j = SparseRows::new(layout.count);
    for entity in sketch.entities.values() {
        if let Entity::Arc { center, start, end } = *entity {
            let mut local = Local::new(sketch, layout, x);
            let (c, s, e) = (local.point(center), local.point(start), local.point(end));
            local.emit(length(sub(e, c)) - length(sub(s, c)), &mut r, &mut j);
        }
    }
    for constraint in sketch.constraints.values() {
        let mut local = Local::new(sketch, layout, x);
        let residuals = constraint.residuals(&mut local);
        for residual in &residuals[..constraint.rows()] {
            local.emit(*residual, &mut r, &mut j);
        }
    }
    (r, j, owners)
}

fn squared(r: &[f64]) -> f64 {
    r.iter().map(|x| x * x).sum()
}

/// The damped step of least norm, `Jᵀ (J Jᵀ + λ s I)⁻¹ r`, with `s` the
/// rows' mean squared length.
fn step(j: &SparseRows, r: &[f64], lambda: f64) -> Option<Vec<f64>> {
    let squares: f64 = (0..j.rows()).flat_map(|k| j.row(k)).map(|(_, v)| v * v).sum();
    let scale = (squares / j.rows().max(1) as f64).max(1e-12);
    solve_damped(j, lambda * scale, r).map(|y| j.transpose_times(&y))
}

/// Moves the unknowns (all but the fixed points and `held`) until every residual
/// is satisfied, and writes them; false, writing nothing, when that fails.
pub fn solve(sketch: &mut Sketch, held: Option<EntityId>) -> bool {
    let layout = Layout::new(sketch, held);
    let mut x = layout.read(sketch);
    let (mut r, mut j, _) = evaluate(sketch, &layout, &x);
    let mut cost = squared(&r);
    let mut lambda = 1e-6;
    for _ in 0..MAX_ITERATIONS {
        if r.iter().all(|v| v.abs() <= TOLERANCE) {
            layout.write(sketch, &x);
            return true;
        }
        let Some(dx) = step(&j, &r, lambda) else {
            lambda *= 10.0;
            continue;
        };
        let trial: Vec<f64> = x.iter().zip(&dx).map(|(a, d)| a - d).collect();
        let (tr, tj, _) = evaluate(sketch, &layout, &trial);
        let trial_cost = squared(&tr);
        if trial_cost < cost {
            (x, r, j, cost) = (trial, tr, tj, trial_cost);
            lambda = (lambda * 0.1).max(1e-12);
        } else {
            lambda *= 10.0;
            if lambda > 1e10 {
                break;
            }
        }
    }
    false
}

/// The constraints that constraint `id`'s rows follow from at the current
/// positions, or `None` when they add to the others.
pub fn dependence(sketch: &Sketch, id: ConstraintId) -> Option<Vec<ConstraintId>> {
    let layout = Layout::new(sketch, None);
    let (_, j, owners) = evaluate(sketch, &layout, &layout.read(sketch));
    let mut basis = RowBasis::new(DEPENDENT);
    let order: Vec<usize> = (0..owners.len())
        .filter(|&k| owners[k] != Owner::Constraint(id))
        .chain((0..owners.len()).filter(|&k| owners[k] == Owner::Constraint(id)))
        .collect();
    let mut on = Vec::new();
    let mut dependent = false;
    for (position, &k) in order.iter().enumerate() {
        let added = basis.add(&j.dense_row(k));
        if let (Added::Dependent(rows), Owner::Constraint(c)) = (added, owners[k])
            && c == id
        {
            dependent = true;
            on.extend(rows.iter().filter(|&&p| p < position).filter_map(|&p| match owners[order[p]] {
                Owner::Constraint(other) if other != id => Some(other),
                _ => None,
            }));
        }
    }
    on.sort_unstable();
    on.dedup();
    dependent.then_some(on)
}

/// The constraints that constraint `id` implies and that do not imply it,
/// such as a point on a line that a midpoint on it makes so.
pub fn implied(sketch: &Sketch, id: ConstraintId) -> Vec<ConstraintId> {
    let layout = Layout::new(sketch, None);
    let (_, j, owners) = evaluate(sketch, &layout, &layout.read(sketch));
    let owners = &owners;
    let rows = |owner: Owner| (0..owners.len()).filter(move |&k| owners[k] == owner);
    let follows = |of: Owner, from: Owner| {
        let mut basis = RowBasis::new(DEPENDENT);
        for k in rows(Owner::Arc).chain(rows(from)) {
            basis.add(&j.dense_row(k));
        }
        rows(of).all(|k| matches!(basis.add(&j.dense_row(k)), Added::Dependent(_)))
    };
    let new = Owner::Constraint(id);
    (sketch.constraints.keys().copied())
        .filter(|&other| other != id)
        .filter(|&other| follows(Owner::Constraint(other), new) && !follows(new, Owner::Constraint(other)))
        .collect()
}

/// The constraints that do not hold where the sketch is (a sketch that
/// could not follow its references).
pub fn unsatisfied(sketch: &Sketch) -> Vec<ConstraintId> {
    let layout = Layout::new(sketch, None);
    let (r, _, owners) = evaluate(sketch, &layout, &layout.read(sketch));
    let mut ids: Vec<ConstraintId> = (r.iter().zip(&owners))
        .filter(|(v, _)| v.abs() > TOLERANCE)
        .filter_map(|(_, owner)| match *owner {
            Owner::Constraint(id) => Some(id),
            Owner::Arc => None,
        })
        .collect();
    ids.dedup();
    ids
}

/// What can still move: the unknowns whose direction the constraints' rows
/// do not span.
pub fn freedom(sketch: &Sketch) -> Freedom {
    let layout = Layout::new(sketch, None);
    let (_, j, _) = evaluate(sketch, &layout, &layout.read(sketch));
    let mut basis = RowBasis::new(DEPENDENT);
    for k in 0..j.rows() {
        basis.add(&j.dense_row(k));
    }
    let free = |i: usize| 1.0 - basis.spans(i) > FREE;
    let mut moving = std::collections::BTreeSet::new();
    for (&id, &i) in &layout.points {
        if free(i) || free(i + 1) {
            moving.insert(id);
        }
    }
    for (&id, &i) in &layout.radii {
        if free(i) {
            moving.insert(id);
        }
    }
    for (&id, entity) in &sketch.entities {
        if entity.points().iter().any(|p| moving.contains(p)) {
            moving.insert(id);
        }
    }
    Freedom {
        free: layout.count - basis.rank(),
        moving,
    }
}

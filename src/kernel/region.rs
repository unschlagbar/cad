//! Closed regions in a plane, from curves that may cross: the faces of the
//! curves' planar arrangement, each an outer loop with its holes. A sketch's
//! profiles are its regions; extrude and revolve take them.
//!
//! Decided in f64 with a tolerance, not exactly: curves come from a solved
//! sketch, whose positions are only as exact as the solver's tolerance.

use std::cmp::Ordering;
use std::f64::consts::TAU;

use super::primitives::circle_segments;
use crate::math::Vec3;
use crate::math::predicates::{Point, Sign, orient2d_points};

/// A curve in the plane, as given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    Line { from: [f64; 2], to: [f64; 2] },
    /// From the angle `start` by `sweep` radians, counter-clockwise when
    /// positive.
    Arc { center: [f64; 2], radius: f64, start: f64, sweep: f64 },
    Circle { center: [f64; 2], radius: f64 },
}

/// A stretch of a loop, from `from` to `to`, part of the curve tagged `tag`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub tag: u32,
    pub from: [f64; 2],
    pub to: [f64; 2],
    pub shape: PieceShape,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PieceShape {
    Line,
    /// From the angle `start` by `sweep`, along the loop.
    Arc { center: [f64; 2], radius: f64, start: f64, sweep: f64 },
}

/// Pieces in order, each ending where the next starts; the region lies on
/// their left.
#[derive(Clone, Debug, PartialEq)]
pub struct Loop {
    pub pieces: Vec<Piece>,
}

/// An outer loop (counter-clockwise) and the holes in it (clockwise).
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub outer: Loop,
    pub holes: Vec<Loop>,
}

impl Region {
    /// The tags of the curves around it, ascending, each once: a name for
    /// the region that survives edits keeping those curves.
    pub fn tags(&self) -> Vec<u32> {
        let mut tags: Vec<u32> = self.loops().flat_map(|l| l.pieces.iter().map(|p| p.tag)).collect();
        tags.sort_unstable();
        tags.dedup();
        tags
    }

    pub fn loops(&self) -> impl Iterator<Item = &Loop> {
        std::iter::once(&self.outer).chain(&self.holes)
    }

    pub fn area(&self) -> f64 {
        self.loops().map(Loop::area).sum()
    }
}

impl Loop {
    /// Signed: positive counter-clockwise.
    pub fn area(&self) -> f64 {
        self.pieces.iter().map(Piece::area_term).sum()
    }

    /// Its points in order, each with the index of the piece that leaves
    /// it: the pieces' ends, and on an arc the points between them at the
    /// angles a full circle of its radius takes (`k` turns of `TAU / n`
    /// from the sketch's X axis), so equal circles share points. Where
    /// chords cross, as they do near curves touching, the fold between
    /// them is cut off at the crossing, which lies within the tolerance of
    /// both curves: the polygon is simple, but for points it passes twice.
    pub fn polygon(&self, tolerance: f64) -> Vec<([f64; 2], usize)> {
        let mut points = self.chords(tolerance);
        let sign = self.area().signum();
        while let Some((i, j, at)) = first_crossing(&points) {
            // Between the crossing chords `i` and `j` lies one loop, around the
            // rest the other; the fold winds the wrong way.
            let inside: Vec<_> = std::iter::once((at, points[i].1)).chain(points[i + 1..=j].iter().copied()).collect();
            let mut outside: Vec<_> = points[j + 1..].iter().chain(&points[..=i]).copied().collect();
            outside.push((at, points[j].1));
            points = if sign * polygon_area(&inside) > sign * polygon_area(&outside) { inside } else { outside };
        }
        points
    }

    fn chords(&self, tolerance: f64) -> Vec<([f64; 2], usize)> {
        let mut points = Vec::new();
        for (i, piece) in self.pieces.iter().enumerate() {
            points.push((piece.from, i));
            let PieceShape::Arc { center, radius, start, sweep } = piece.shape else {
                continue;
            };
            let n = i64::from(circle_segments(radius, tolerance));
            let step = TAU / n as f64;
            // Grid angles closer to an end than this would make a sliver.
            let gap = step * 1e-3;
            let (low, high) = if sweep > 0.0 { (start, start + sweep) } else { (start + sweep, start) };
            let mut ks: Vec<i64> = ((((low + gap) / step).ceil() as i64)..)
                .take_while(|&k| (k as f64) * step < high - gap)
                .collect();
            if sweep < 0.0 {
                ks.reverse();
            }
            for k in ks {
                let angle = TAU * k.rem_euclid(n) as f64 / n as f64;
                points.push((Piece::on_circle(center, radius, angle), i));
            }
        }
        points
    }

    /// Whether `p` lies inside, by the parity of the loop's crossings with
    /// a ray toward +x.
    fn contains(&self, p: [f64; 2]) -> bool {
        self.pieces.iter().map(|piece| piece.crossings(p)).sum::<usize>() % 2 == 1
    }
}

impl Piece {
    /// Its share of the loop's area: the triangle from the origin to its
    /// chord, plus the circular segment between chord and arc.
    fn area_term(&self) -> f64 {
        let chord = cross(self.from, self.to) / 2.0;
        match self.shape {
            PieceShape::Line => chord,
            PieceShape::Arc { radius, sweep, .. } => chord + radius * radius / 2.0 * (sweep - sweep.sin()),
        }
    }

    /// The point at `angle` on its circle.
    fn on_circle(center: [f64; 2], radius: f64, angle: f64) -> [f64; 2] {
        [center[0] + radius * angle.cos(), center[1] + radius * angle.sin()]
    }

    /// How often a ray from `p` toward +x crosses it, counting each end as
    /// lying just above its height, so a ray through a joint counts once.
    fn crossings(&self, p: [f64; 2]) -> usize {
        let segment = |a: [f64; 2], b: [f64; 2]| {
            let (above_a, above_b) = (a[1] > p[1], b[1] > p[1]);
            if above_a == above_b {
                return 0;
            }
            let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            usize::from(x > p[0])
        };
        match self.shape {
            PieceShape::Line => segment(self.from, self.to),
            PieceShape::Arc { center, radius, start, sweep } => {
                // Split where the circle's height turns (top and bottom), so
                // each stretch crosses the ray's height at most once, on the
                // side of the centre its middle lies on.
                let mut stops = vec![0.0, sweep.abs()];
                stops.extend(
                    [TAU / 4.0, 3.0 * TAU / 4.0]
                        .into_iter()
                        .map(|a| offset(a, start, sweep))
                        .filter(|&t| t > 0.0 && t < sweep.abs()),
                );
                stops.sort_by(f64::total_cmp);
                let at = |i: usize| match i {
                    0 => self.from,
                    i if i == stops.len() - 1 => self.to,
                    i => Self::on_circle(center, radius, start + stops[i] * sweep.signum()),
                };
                let dy = p[1] - center[1];
                let dx = (radius * radius - dy * dy).max(0.0).sqrt();
                (1..stops.len())
                    .filter(|&i| (at(i - 1)[1] > p[1]) != (at(i)[1] > p[1]))
                    .filter(|&i| {
                        let middle = start + (stops[i - 1] + stops[i]) / 2.0 * sweep.signum();
                        let x = if middle.cos() >= 0.0 { center[0] + dx } else { center[0] - dx };
                        x > p[0]
                    })
                    .count()
            }
        }
    }
}

fn polygon_area(points: &[([f64; 2], usize)]) -> f64 {
    (0..points.len()).map(|k| cross(points[k].0, points[(k + 1) % points.len()].0)).sum::<f64>() / 2.0
}

/// The first two chords of a closed polygon that cross or touch, other than
/// at a point they share, and where.
fn first_crossing(points: &[([f64; 2], usize)]) -> Option<(usize, usize, [f64; 2])> {
    let n = points.len();
    let chord = |k: usize| (points[k].0, points[(k + 1) % n].0);
    let lifted = |p: [f64; 2]| Point::Explicit(Vec3::new(p[0], p[1], 0.0));
    let orient = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| orient2d_points(2, [&lifted(a), &lifted(b), &lifted(c)]);
    let apart = |(a, b): ([f64; 2], [f64; 2]), (c, d): ([f64; 2], [f64; 2])| {
        a[0].max(b[0]) < c[0].min(d[0])
            || c[0].max(d[0]) < a[0].min(b[0])
            || a[1].max(b[1]) < c[1].min(d[1])
            || c[1].max(d[1]) < a[1].min(b[1])
    };
    for i in 0..n {
        let (a, b) = chord(i);
        for j in i + 2..n {
            let (c, d) = chord(j);
            if apart((a, b), (c, d)) || [a, b].iter().any(|p| *p == c || *p == d) {
                continue;
            }
            let (s, t) = (orient(a, b, c), orient(a, b, d));
            let (u, v) = (orient(c, d, a), orient(c, d, b));
            if s != t && u != v && !(s == Sign::Zero && t == Sign::Zero) {
                let (e, f) = (sub(b, a), sub(d, c));
                let along = cross(sub(c, a), f) / cross(e, f);
                return Some((i, j, [a[0] + along * e[0], a[1] + along * e[1]]));
            }
        }
    }
    None
}

fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// How far along a sweep from `start` the angle `a` lies, in the sweep's
/// direction: in `[0, |sweep|]` when it lies on it.
fn offset(a: f64, start: f64, sweep: f64) -> f64 {
    let turned = if sweep >= 0.0 { a - start } else { start - a };
    turned.rem_euclid(TAU)
}

/// A curve as a path that can be split: its point and tangent at a
/// parameter (a line's length fraction, an arc's angle from its start).
#[derive(Clone, Copy)]
struct Path {
    tag: u32,
    curve: Curve,
}

impl Path {
    fn end(&self) -> f64 {
        match self.curve {
            Curve::Line { .. } => 1.0,
            Curve::Arc { sweep, .. } => sweep.abs(),
            Curve::Circle { .. } => TAU,
        }
    }

    fn closed(&self) -> bool {
        matches!(self.curve, Curve::Circle { .. })
    }

    fn circle(&self) -> Option<([f64; 2], f64, f64, f64)> {
        match self.curve {
            Curve::Line { .. } => None,
            Curve::Arc { center, radius, start, sweep } => Some((center, radius, start, sweep)),
            Curve::Circle { center, radius } => Some((center, radius, 0.0, TAU)),
        }
    }

    fn at(&self, t: f64) -> [f64; 2] {
        match self.curve {
            Curve::Line { from, to } => [from[0] + t * (to[0] - from[0]), from[1] + t * (to[1] - from[1])],
            _ => {
                let (center, radius, start, sweep) = self.circle().unwrap();
                Piece::on_circle(center, radius, start + t * sweep.signum())
            }
        }
    }

    /// The parameter of `p`, a point on the curve's line or circle, if it
    /// lies on the curve within `eps` (a length).
    fn parameter(&self, p: [f64; 2], eps: f64) -> Option<f64> {
        match self.curve {
            Curve::Line { from, to } => {
                let d = sub(to, from);
                let len2 = d[0] * d[0] + d[1] * d[1];
                let t = ((p[0] - from[0]) * d[0] + (p[1] - from[1]) * d[1]) / len2;
                let slack = eps / len2.sqrt();
                (-slack..=1.0 + slack).contains(&t).then_some(t.clamp(0.0, 1.0))
            }
            _ => {
                let (center, radius, start, sweep) = self.circle().unwrap();
                let a = (p[1] - center[1]).atan2(p[0] - center[0]);
                let t = offset(a, start, sweep);
                let slack = eps / radius;
                if t <= sweep.abs() + slack {
                    Some(t.min(sweep.abs()))
                } else if TAU - t <= slack {
                    Some(0.0)
                } else {
                    None
                }
            }
        }
    }

    /// The piece between parameters `a < b`, from vertex `from` to `to`.
    fn piece(&self, a: f64, b: f64, from: [f64; 2], to: [f64; 2]) -> Piece {
        let shape = match self.circle() {
            None => PieceShape::Line,
            Some((center, radius, start, sweep)) => PieceShape::Arc {
                center,
                radius,
                start: start + a * sweep.signum(),
                sweep: (b - a) * sweep.signum(),
            },
        };
        Piece { tag: self.tag, from, to, shape }
    }
}

/// Where two curves meet: points on both, within `eps`.
fn meetings(a: &Path, b: &Path, eps: f64) -> Vec<[f64; 2]> {
    let candidates = match (a.circle(), b.circle()) {
        (None, None) => {
            let (Curve::Line { from: p, to: q }, Curve::Line { from: r, to: s }) = (a.curve, b.curve) else {
                unreachable!()
            };
            let (d, e) = (sub(q, p), sub(s, r));
            let denom = cross(d, e);
            if denom.abs() <= 1e-15 * (d[0].hypot(d[1]) * e[0].hypot(e[1])) {
                Vec::new()
            } else {
                let t = cross(sub(r, p), e) / denom;
                vec![[p[0] + t * d[0], p[1] + t * d[1]]]
            }
        }
        (None, Some((c, r, ..))) | (Some((c, r, ..)), None) => {
            let line = if a.circle().is_none() { a } else { b };
            let Curve::Line { from: p, to: q } = line.curve else { unreachable!() };
            let d = sub(q, p);
            let len = d[0].hypot(d[1]);
            let u = [d[0] / len, d[1] / len];
            let w = sub(p, c);
            let along = -(w[0] * u[0] + w[1] * u[1]);
            let foot = [p[0] + along * u[0], p[1] + along * u[1]];
            let h = dist(foot, c);
            if h > r + eps {
                Vec::new()
            } else {
                let half = (r * r - h * h).max(0.0).sqrt();
                vec![[foot[0] - half * u[0], foot[1] - half * u[1]], [foot[0] + half * u[0], foot[1] + half * u[1]]]
            }
        }
        (Some((c1, r1, ..)), Some((c2, r2, ..))) => {
            let d = dist(c1, c2);
            if d <= eps || d > r1 + r2 + eps || d < (r1 - r2).abs() - eps {
                Vec::new()
            } else {
                let along = (d * d + r1 * r1 - r2 * r2) / (2.0 * d);
                let half = (r1 * r1 - along * along).max(0.0).sqrt();
                let u = [(c2[0] - c1[0]) / d, (c2[1] - c1[1]) / d];
                let foot = [c1[0] + along * u[0], c1[1] + along * u[1]];
                vec![[foot[0] - half * u[1], foot[1] + half * u[0]], [foot[0] + half * u[1], foot[1] - half * u[0]]]
            }
        }
    };
    // An end on the other curve, which parallel lines and touching curves
    // would miss.
    let ends = [a, b].into_iter().filter(|p| !p.closed()).flat_map(|p| [p.at(0.0), p.at(p.end())]);
    candidates.into_iter().chain(ends).filter(|&p| a.parameter(p, eps).is_some() && b.parameter(p, eps).is_some()).collect()
}

/// An edge of the arrangement: a piece between two vertices.
struct Edge {
    piece: Piece,
    ends: [usize; 2],
    alive: bool,
}

/// The regions the curves bound. Curves that bound nothing (open ends,
/// lone lines) are ignored; overlapping curves are not merged.
pub fn regions(curves: &[(u32, Curve)]) -> Vec<Region> {
    let paths: Vec<Path> = curves.iter().map(|&(tag, curve)| Path { tag, curve }).collect();
    let extent = paths
        .iter()
        .flat_map(|p| [p.at(0.0), p.at(p.end())])
        .chain(paths.iter().filter_map(|p| p.circle()).map(|(c, r, ..)| [c[0].abs() + r, c[1].abs() + r]))
        .fold(1.0, |m: f64, p| m.max(p[0].abs()).max(p[1].abs()));
    let eps = 1e-8 * extent;

    // Split points per curve, then vertices clustered within `eps`.
    let mut splits: Vec<Vec<f64>> = paths.iter().map(|p| if p.closed() { vec![] } else { vec![0.0, p.end()] }).collect();
    for i in 0..paths.len() {
        for j in i + 1..paths.len() {
            for p in meetings(&paths[i], &paths[j], eps) {
                for (k, at) in [(i, p), (j, p)] {
                    if let Some(t) = paths[k].parameter(at, eps) {
                        splits[k].push(t);
                    }
                }
            }
        }
    }
    let mut vertices: Vec<[f64; 2]> = Vec::new();
    let mut edges: Vec<Edge> = Vec::new();
    for (path, ts) in paths.iter().zip(&mut splits) {
        if path.closed() && ts.is_empty() {
            ts.push(0.0);
        }
        ts.sort_by(f64::total_cmp);
        // Stops at distinct vertices; a closed curve ends where it starts.
        let mut stops: Vec<(f64, usize)> = Vec::new();
        for &t in ts.iter() {
            let v = vertex(&mut vertices, path.at(t), eps);
            if stops.last().map(|s| s.1) != Some(v) {
                stops.push((t, v));
            }
        }
        if path.closed() {
            while stops.len() > 1 && stops.last().map(|s| s.1) == Some(stops[0].1) {
                stops.pop();
            }
            stops.push((stops[0].0 + TAU, stops[0].1));
        }
        for w in stops.windows(2) {
            let ((a, u), (b, v)) = (w[0], w[1]);
            let piece = path.piece(a, b, vertices[u], vertices[v]);
            edges.push(Edge { piece, ends: [u, v], alive: true });
        }
    }

    loop {
        prune_open_ends(&mut edges, vertices.len());
        let cycles = trace(&edges, vertices.len());
        // An edge with the same cycle on both sides bounds nothing.
        let mut bridged = false;
        for cycle in &cycles {
            for &(e, forward) in cycle {
                if cycle.contains(&(e, !forward)) {
                    edges[e].alive = false;
                    bridged = true;
                }
            }
        }
        if !bridged {
            return nest(cycles.iter().map(|c| loop_of(&edges, c)).collect());
        }
    }
}

/// The vertex within a few `eps` of `p`, added if there is none.
fn vertex(vertices: &mut Vec<[f64; 2]>, p: [f64; 2], eps: f64) -> usize {
    match vertices.iter().position(|&v| dist(v, p) <= 4.0 * eps) {
        Some(v) => v,
        None => {
            vertices.push(p);
            vertices.len() - 1
        }
    }
}

/// Drops edges with an end no other edge reaches, until none is left.
fn prune_open_ends(edges: &mut [Edge], vertices: usize) {
    loop {
        let mut degree = vec![0; vertices];
        for e in edges.iter().filter(|e| e.alive) {
            degree[e.ends[0]] += 1;
            degree[e.ends[1]] += 1;
        }
        let mut changed = false;
        for e in edges.iter_mut().filter(|e| e.alive) {
            if degree[e.ends[0]] == 1 || degree[e.ends[1]] == 1 {
                e.alive = false;
                changed = true;
            }
        }
        if !changed {
            return;
        }
    }
}

/// The direction an edge leaves its start (`forward`) or its end, and how
/// it bends: counter-clockwise positive.
fn leaving(piece: &Piece, forward: bool) -> (f64, f64) {
    let sign = if forward { 1.0 } else { -1.0 };
    match piece.shape {
        PieceShape::Line => {
            let d = sub(piece.to, piece.from);
            ((sign * d[1]).atan2(sign * d[0]), 0.0)
        }
        PieceShape::Arc { radius, start, sweep, .. } => {
            let (angle, turn) = if forward { (start, sweep.signum()) } else { (start + sweep, -sweep.signum()) };
            let tangent = angle + turn * TAU / 4.0;
            (tangent.rem_euclid(TAU), turn / radius)
        }
    }
}

/// The cycles of half-edges `(edge, forward)` with their face on the left:
/// at each vertex a path turns to the next edge clockwise from the one it
/// came along.
fn trace(edges: &[Edge], vertices: usize) -> Vec<Vec<(usize, bool)>> {
    let mut around: Vec<Vec<(usize, bool, f64, f64)>> = vec![Vec::new(); vertices];
    for (e, edge) in edges.iter().enumerate().filter(|(_, e)| e.alive) {
        for forward in [true, false] {
            let (angle, bend) = leaving(&edge.piece, forward);
            let at = if forward { edge.ends[0] } else { edge.ends[1] };
            around[at].push((e, forward, angle.rem_euclid(TAU), bend));
        }
    }
    for list in &mut around {
        list.sort_by(|a, b| match (a.2 - b.2).abs() <= 1e-9 {
            true => a.3.total_cmp(&b.3),
            false => a.2.total_cmp(&b.2),
        });
    }
    let mut seen = std::collections::HashSet::new();
    let mut cycles = Vec::new();
    for e in (0..edges.len()).filter(|&e| edges[e].alive) {
        for forward in [true, false] {
            if seen.contains(&(e, forward)) {
                continue;
            }
            let mut cycle = Vec::new();
            let mut half = (e, forward);
            while seen.insert(half) {
                cycle.push(half);
                let (h, f) = half;
                let at = if f { edges[h].ends[1] } else { edges[h].ends[0] };
                let list = &around[at];
                let back = list.iter().position(|&(x, g, ..)| x == h && g != f).expect("the twin leaves here");
                let (next, next_forward, ..) = list[(back + list.len() - 1) % list.len()];
                half = (next, next_forward);
            }
            cycles.push(cycle);
        }
    }
    cycles
}

fn loop_of(edges: &[Edge], cycle: &[(usize, bool)]) -> Loop {
    let pieces = cycle
        .iter()
        .map(|&(e, forward)| {
            let p = edges[e].piece;
            match forward {
                true => p,
                false => Piece {
                    from: p.to,
                    to: p.from,
                    shape: match p.shape {
                        PieceShape::Line => PieceShape::Line,
                        PieceShape::Arc { center, radius, start, sweep } => {
                            PieceShape::Arc { center, radius, start: start + sweep, sweep: -sweep }
                        }
                    },
                    ..p
                },
            }
        })
        .collect();
    Loop { pieces }
}

/// Counter-clockwise loops are regions; each clockwise loop is the outside
/// of a connected group of curves and becomes a hole of the smallest region
/// around it, or bounds nothing.
fn nest(loops: Vec<Loop>) -> Vec<Region> {
    let (outer, inner): (Vec<Loop>, Vec<Loop>) = loops.into_iter().partition(|l| l.area() > 0.0);
    let mut regions: Vec<Region> = outer.into_iter().map(|outer| Region { outer, holes: Vec::new() }).collect();
    for hole in inner {
        let probe = hole.pieces[0].from;
        let around = (0..regions.len())
            .filter(|&r| regions[r].outer.contains(probe) && !shares_a_point(&regions[r].outer, &hole))
            .min_by(|&a, &b| regions[a].outer.area().partial_cmp(&regions[b].outer.area()).unwrap_or(Ordering::Equal));
        if let Some(r) = around {
            regions[r].holes.push(hole);
        }
    }
    regions
}

/// Loops of one connected group share their points.
fn shares_a_point(a: &Loop, b: &Loop) -> bool {
    a.pieces.iter().any(|p| b.pieces.iter().any(|q| p.from == q.from))
}

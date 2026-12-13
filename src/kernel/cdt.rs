//! A triangle split by points and segments in its plane: every point becomes
//! a vertex, every segment a chain of edges. Decided exactly in a projection
//! along an axis the triangle is not parallel to. Not a Delaunay
//! triangulation, but [`Triangulation::improve`] flips edges away from
//! slivers.

use std::collections::{HashMap, HashSet};

use crate::math::Vec3;
use crate::math::predicates::{Point, Sign, compare_on, orient2d_approx, orient2d_points};

pub struct Triangulation {
    axis: usize,
    /// The input triangle's orientation in the projection: every triangle
    /// here has it.
    front: Sign,
    points: Vec<Point>,
    /// Each point's box (`Point::approx`), which decides most orientations.
    boxes: Vec<(Vec3, f64)>,
    /// The caller's id of each point.
    ids: Vec<u32>,
    local: HashMap<u32, u32>,
    triangles: Vec<[u32; 3]>,
    /// Each directed edge's triangle.
    edges: HashMap<(u32, u32), usize>,
    /// A triangle at each point.
    at: Vec<usize>,
    /// The edges segments made, lower point first: never flipped.
    fixed: HashSet<(u32, u32)>,
    /// Where the last point was found: the next one is usually near it.
    last: usize,
    /// The state of the walk's choices (xorshift).
    choice: u32,
}

impl Triangulation {
    /// The triangle `corners`, with the caller's ids. It must not be degenerate.
    pub fn new(corners: [(u32, Point); 3]) -> Self {
        let [a, b, c] = corners.each_ref().map(|(_, p)| p);
        let (axis, front) = (0..3)
            .map(|axis| (axis, orient2d_points(axis, [a, b, c])))
            .max_by_key(|&(axis, s)| (s != Sign::Zero, axis == largest_axis([a, b, c])))
            .filter(|&(_, s)| s != Sign::Zero)
            .expect("a triangle that is not degenerate");
        let (ids, points): (Vec<u32>, Vec<Point>) = corners.into_iter().unzip();
        let mut triangulation = Self {
            axis,
            front,
            boxes: points.iter().map(Point::approx).collect(),
            points,
            local: ids.iter().enumerate().map(|(i, &id)| (id, i as u32)).collect(),
            ids,
            triangles: Vec::new(),
            edges: HashMap::new(),
            at: vec![0; 3],
            fixed: HashSet::new(),
            last: 0,
            choice: 0x9e37_79b9,
        };
        triangulation.add([0, 1, 2]);
        triangulation
    }

    pub fn axis(&self) -> usize {
        self.axis
    }

    /// The input triangle's orientation in the projection along [`Self::axis`].
    pub fn front(&self) -> Sign {
        self.front
    }

    /// The edge of the input triangle that `p`, a point in it with the box
    /// `near` (`Point::approx`), lies on: edge `i` runs from corner `i` to
    /// corner `i + 1`.
    pub fn border_edge(&self, p: &Point, near: (Vec3, f64)) -> Option<usize> {
        let c = &self.points[..3];
        (0..3).find(|&e| {
            let f = (e + 1) % 3;
            orient2d_approx(self.axis, [self.boxes[e], self.boxes[f], near])
                .unwrap_or_else(|| orient2d_points(self.axis, [&c[e], &c[f], p]))
                == Sign::Zero
        })
    }

    /// The triangles, as the caller's ids, oriented like the input triangle.
    pub fn triangles(&self) -> impl Iterator<Item = [u32; 3]> + '_ {
        self.triangles.iter().map(|t| t.map(|i| self.ids[i as usize]))
    }

    /// Positive when `k` lies left of `i` to `j`, seen like the input triangle.
    fn orient(&self, i: u32, j: u32, k: u32) -> Sign {
        let [i, j, k] = [i, j, k].map(|v| v as usize);
        let sign = orient2d_approx(self.axis, [self.boxes[i], self.boxes[j], self.boxes[k]]).unwrap_or_else(|| {
            orient2d_points(self.axis, [&self.points[i], &self.points[j], &self.points[k]])
        });
        sign * self.front
    }

    fn add(&mut self, tri: [u32; 3]) {
        let t = self.triangles.len();
        self.triangles.push(tri);
        self.link(t);
    }

    fn replace(&mut self, t: usize, tri: [u32; 3]) {
        self.unlink(t);
        self.triangles[t] = tri;
        self.link(t);
    }

    /// Removes triangles, given in ascending order. Their points must be
    /// covered again by triangles added afterwards.
    fn remove(&mut self, ascending: &[usize]) {
        for &t in ascending.iter().rev() {
            self.unlink(t);
            let last = self.triangles.len() - 1;
            if t != last {
                self.unlink(last);
                self.triangles.swap(t, last);
                self.link(t);
            }
            self.triangles.pop();
        }
    }

    fn link(&mut self, t: usize) {
        let tri = self.triangles[t];
        for k in 0..3 {
            self.edges.insert((tri[k], tri[(k + 1) % 3]), t);
            self.at[tri[k] as usize] = t;
        }
    }

    fn unlink(&mut self, t: usize) {
        let tri = self.triangles[t];
        for k in 0..3 {
            self.edges.remove(&(tri[k], tri[(k + 1) % 3]));
        }
    }

    /// The triangle with the directed edge `i` to `j`.
    fn across(&self, i: u32, j: u32) -> Option<usize> {
        self.edges.get(&(i, j)).copied()
    }

    fn has_edge(&self, i: u32, j: u32) -> bool {
        self.edges.contains_key(&(i, j)) || self.edges.contains_key(&(j, i))
    }

    /// The triangles around point `u`.
    fn fan(&self, u: u32) -> Vec<usize> {
        let start = self.at[u as usize];
        let mut fan = vec![start];
        // Counter-clockwise: across the edge from `u` to the triangle's last point.
        let mut t = start;
        loop {
            let tri = self.triangles[t];
            let k = tri.iter().position(|&x| x == u).unwrap();
            match self.across(u, tri[(k + 2) % 3]) {
                Some(n) if n == start => return fan,
                Some(n) => {
                    fan.push(n);
                    t = n;
                }
                None => break,
            }
        }
        // On the border: the rest lies clockwise from the start.
        let mut t = start;
        loop {
            let tri = self.triangles[t];
            let k = tri.iter().position(|&x| x == u).unwrap();
            match self.across(tri[(k + 1) % 3], u) {
                Some(n) => {
                    fan.push(n);
                    t = n;
                }
                None => return fan,
            }
        }
    }

    /// The triangle that holds point `p`, on its border or inside, by a
    /// walk from the last one found; the edge to cross is chosen at random,
    /// because a walk with a fixed order can circle in a triangulation that
    /// is not Delaunay (Devillers, Pion, Teillaud, "Walking in a
    /// triangulation", 2002).
    fn locate(&mut self, p: u32) -> (usize, [Sign; 3]) {
        let mut t = self.last.min(self.triangles.len() - 1);
        loop {
            let [a, b, c] = self.triangles[t];
            let sides = [self.orient(a, b, p), self.orient(b, c, p), self.orient(c, a, p)];
            self.choice ^= self.choice << 13;
            self.choice ^= self.choice >> 17;
            self.choice ^= self.choice << 5;
            let first = self.choice as usize % 3;
            let Some(e) = (0..3).map(|i| (first + i) % 3).find(|&e| sides[e] == Sign::Negative) else {
                self.last = t;
                return (t, sides);
            };
            let tri = self.triangles[t];
            let id = self.ids[p as usize];
            t = self.across(tri[(e + 1) % 3], tri[e]).unwrap_or_else(|| panic!("point {id} lies outside the triangle"));
        }
    }

    /// Adds a point, with its box `near` (`Point::approx`), inside the
    /// triangle or on its border; one with an id already here is skipped.
    /// Points with different ids must differ.
    pub fn insert_point(&mut self, id: u32, point: Point, near: (Vec3, f64)) {
        if self.local.contains_key(&id) {
            return;
        }
        let p = self.points.len() as u32;
        self.boxes.push(near);
        self.points.push(point);
        self.ids.push(id);
        self.local.insert(id, p);
        self.at.push(0);
        let (t, sides) = self.locate(p);
        let [a, b, c] = self.triangles[t];
        match sides.iter().filter(|&&s| s == Sign::Zero).count() {
            0 => {
                self.replace(t, [a, b, p]);
                self.add([b, c, p]);
                self.add([c, a, p]);
            }
            1 => {
                let edge = sides.iter().position(|&s| s == Sign::Zero).unwrap();
                let tri = self.triangles[t];
                let (x, y, z) = (tri[edge], tri[(edge + 1) % 3], tri[(edge + 2) % 3]);
                let neighbour = self.across(y, x);
                self.replace(t, [x, p, z]);
                self.add([p, y, z]);
                if let Some(n) = neighbour {
                    let w = third(self.triangles[n], y, x);
                    self.replace(n, [y, p, w]);
                    self.add([p, x, w]);
                }
            }
            _ => panic!("point {id} coincides with a vertex"),
        }
    }

    /// Makes the segment between two inserted points a chain of edges, and
    /// calls `piece` with the caller's ids of each of them. Segments must not
    /// cross each other, except at their ends.
    pub fn insert_segment(&mut self, from: u32, to: u32, mut piece: impl FnMut(u32, u32)) {
        let (Some(&(mut u)), Some(&v)) = (self.local.get(&from), self.local.get(&to)) else {
            panic!("segment {from} to {to} between points not inserted");
        };
        while u != v {
            let reached = self.advance(u, v);
            self.fixed.insert((u.min(reached), u.max(reached)));
            piece(self.ids[u as usize], self.ids[reached as usize]);
            u = reached;
        }
    }

    /// Flips each edge that no segment made while that makes the smallest
    /// angle of its two triangles larger. Ear clipping leaves slivers at
    /// points nearly in line, which the rounding of a result tips through
    /// their neighbours. A flip is decided exactly; only the angles are in
    /// f64, and every flip raises the sorted angles, so it ends.
    pub fn improve(&mut self) {
        let mut pending: Vec<(u32, u32)> = (self.triangles.iter())
            .flat_map(|&[a, b, c]| [(a, b), (b, c), (c, a)])
            .filter(|&(i, j)| i < j)
            .collect();
        while let Some((i, j)) = pending.pop() {
            if self.fixed.contains(&(i.min(j), i.max(j))) {
                continue;
            }
            let (Some(t), Some(n)) = (self.across(i, j), self.across(j, i)) else {
                continue;
            };
            let (q, w) = (third(self.triangles[t], i, j), third(self.triangles[n], j, i));
            let made = [[i, w, q], [w, j, q]];
            let sharpest = |tris: [[u32; 3]; 2]| tris.map(|t| self.sharpest(t)).into_iter().fold(f64::NEG_INFINITY, f64::max);
            if sharpest(made) >= sharpest([self.triangles[t], self.triangles[n]])
                || made.iter().any(|&[a, b, c]| self.orient(a, b, c) != Sign::Positive)
            {
                continue;
            }
            self.unlink(t);
            self.unlink(n);
            self.triangles[t] = made[0];
            self.triangles[n] = made[1];
            self.link(t);
            self.link(n);
            pending.extend([(i, w), (w, j), (j, q), (q, i)]);
        }
    }

    /// The cosine of a triangle's smallest angle, the same for any order of
    /// its points: larger for a sharper triangle.
    fn sharpest(&self, t: [u32; 3]) -> f64 {
        let p = t.map(|i| self.boxes[i as usize].0);
        (0..3)
            .map(|k| {
                let (u, v) = (p[(k + 1) % 3] - p[k], p[(k + 2) % 3] - p[k]);
                u.dot(v) / (u.length() * v.length())
            })
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// Makes the segment from `u` toward `v` an edge up to the first vertex on
    /// it, and returns that vertex.
    fn advance(&mut self, u: u32, v: u32) -> u32 {
        if self.has_edge(u, v) {
            return v;
        }
        // The triangle at `u` the segment leaves through, or a vertex on it.
        let mut start = None;
        for t in self.fan(u) {
            let tri = self.triangles[t];
            let k = tri.iter().position(|&x| x == u).unwrap();
            let (a, b) = (tri[(k + 1) % 3], tri[(k + 2) % 3]);
            let (sa, sb) = (self.orient(u, v, a), self.orient(u, v, b));
            if sa == Sign::Zero && self.ahead(u, v, a) {
                return a;
            }
            if sb == Sign::Zero && self.ahead(u, v, b) {
                return b;
            }
            if sa == Sign::Negative && sb == Sign::Positive {
                start = Some((t, a, b));
                break;
            }
        }
        let (t, mut right, mut left) = start.expect("the segment leaves its start");
        let mut removed = vec![t];
        let (mut lefts, mut rights) = (vec![left], vec![right]);
        // Walk across the triangles the segment passes through, to `v` or a vertex on it.
        let end = loop {
            let n = self.across(left, right).expect("the segment stays inside the triangle");
            removed.push(n);
            let c = third(self.triangles[n], left, right);
            if c == v {
                break v;
            }
            match self.orient(u, v, c) {
                Sign::Positive => {
                    lefts.push(c);
                    left = c;
                }
                Sign::Negative => {
                    rights.push(c);
                    right = c;
                }
                Sign::Zero => break c,
            }
        };
        removed.sort_unstable();
        self.remove(&removed);
        // Both sides counter-clockwise: left of u to end, then right of it.
        let mut left_polygon = vec![u, end];
        left_polygon.extend(lefts.into_iter().rev());
        let mut right_polygon = vec![end, u];
        right_polygon.extend(rights);
        self.fill(left_polygon);
        self.fill(right_polygon);
        end
    }

    /// Whether `x`, on the line through `u` and `v`, lies on the side of `u` that `v` does.
    fn ahead(&self, u: u32, v: u32, x: u32) -> bool {
        let p = |i: u32| &self.points[i as usize];
        let axes = [(self.axis + 1) % 3, (self.axis + 2) % 3];
        axes.into_iter()
            .map(|k| (compare_on(k, p(u), p(v)), compare_on(k, p(u), p(x))))
            .find(|(uv, _)| !uv.is_eq())
            .is_some_and(|(uv, ux)| uv == ux)
    }

    /// Triangulates a simple counter-clockwise polygon by ear clipping.
    fn fill(&mut self, mut polygon: Vec<u32>) {
        while polygon.len() > 3 {
            let n = polygon.len();
            let ear = (0..n)
                .find(|&i| {
                    let [a, b, c] = [polygon[(i + n - 1) % n], polygon[i], polygon[(i + 1) % n]];
                    self.orient(a, b, c) == Sign::Positive
                        && polygon.iter().all(|&x| {
                            x == a
                                || x == b
                                || x == c
                                || [(a, b), (b, c), (c, a)]
                                    .iter()
                                    .any(|&(p, q)| self.orient(p, q, x) == Sign::Negative)
                        })
                })
                .expect("a simple polygon has an ear");
            self.add([polygon[(ear + n - 1) % n], polygon[ear], polygon[(ear + 1) % n]]);
            polygon.remove(ear);
        }
        if let [a, b, c] = polygon[..] {
            debug_assert_eq!(self.orient(a, b, c), Sign::Positive);
            self.add([a, b, c]);
        }
    }
}

/// Triangles covering what the closed `loops` of `points` bound in the XY
/// plane (inside an odd number of them), counter-clockwise seen from +Z,
/// as indices into `points`. Loops may share points but must not cross.
pub fn fill(points: &[[f64; 2]], loops: &[Vec<u32>]) -> Vec<[u32; 3]> {
    let (mut low, mut high) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in loops.iter().flatten().map(|&i| points[i as usize]) {
        for k in 0..2 {
            low[k] = low[k].min(p[k]);
            high[k] = high[k].max(p[k]);
        }
    }
    let center = [(low[0] + high[0]) / 2.0, (low[1] + high[1]) / 2.0];
    let size = (high[0] - low[0]).max(high[1] - low[1]).max(1.0) * 4.0;
    let point = |p: [f64; 2]| Point::Explicit(Vec3::new(p[0], p[1], 0.0));
    // A triangle around them all, counter-clockwise; its corners' ids follow the points'.
    let outer = points.len() as u32;
    let corners = [[-2.0, -1.0], [2.0, -1.0], [0.0, 2.0]]
        .map(|[x, y]| point([center[0] + x * size, center[1] + y * size]));
    let mut cdt = Triangulation::new([0, 1, 2].map(|k| (outer + k, corners[k as usize].clone())));
    for &i in loops.iter().flatten() {
        let p = point(points[i as usize]);
        let near = p.approx();
        cdt.insert_point(i, p, near);
    }
    let mut walls = HashSet::new();
    for l in loops {
        for (k, &from) in l.iter().enumerate() {
            cdt.insert_segment(from, l[(k + 1) % l.len()], |a, b| {
                walls.insert((a.min(b), a.max(b)));
            });
        }
    }
    cdt.improve();

    // Parity flips across each wall, from the outside at the corners.
    let triangles: Vec<[u32; 3]> = cdt.triangles().collect();
    let by_edge: HashMap<(u32, u32), usize> =
        (triangles.iter().enumerate()).flat_map(|(t, &[a, b, c])| [((a, b), t), ((b, c), t), ((c, a), t)]).collect();
    let mut parity: Vec<Option<bool>> = vec![None; triangles.len()];
    let start = triangles.iter().position(|t| t.contains(&outer)).expect("a triangle at a corner");
    parity[start] = Some(false);
    let mut pending = vec![start];
    while let Some(t) = pending.pop() {
        let [a, b, c] = triangles[t];
        for (i, j) in [(a, b), (b, c), (c, a)] {
            if let Some(&n) = by_edge.get(&(j, i))
                && parity[n].is_none()
            {
                parity[n] = Some(parity[t].unwrap() != walls.contains(&(i.min(j), i.max(j))));
                pending.push(n);
            }
        }
    }
    (triangles.into_iter().zip(parity)).filter(|(_, p)| *p == Some(true)).map(|(t, _)| t).collect()
}

/// The vertex of `t` other than `i` and `j`.
fn third(t: [u32; 3], i: u32, j: u32) -> u32 {
    *t.iter().find(|&&x| x != i && x != j).unwrap()
}

/// The axis of the largest normal component in f64: usually the projection
/// that keeps the triangle largest.
fn largest_axis(points: [&Point; 3]) -> usize {
    let [a, b, c] = points.map(Point::to_vec3);
    let n = (b - a).cross(c - a).to_array();
    (0..3).max_by(|&i, &j| n[i].abs().total_cmp(&n[j].abs())).unwrap()
}

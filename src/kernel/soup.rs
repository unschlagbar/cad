//! Triangles over points before they are a mesh: welded, cleaned, how they
//! meet at their sides, and whether they bound a solid.

use std::collections::{HashMap, HashSet};

use super::Triangle;
use super::self_intersect::{crosses, self_intersections};
use crate::math::Vec3;
use crate::math::predicates::{Point, Sign, orient2d_points};

/// What keeps triangles from bounding a solid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Check {
    /// Sides with a triangle on one side only.
    pub open_edges: usize,
    /// Sides of more than two triangles.
    pub non_manifold_edges: usize,
    /// Sides whose two triangles run them the same way: they face apart.
    pub misoriented_edges: usize,
    /// Pairs of triangles that cross or touch away from their shared points.
    pub crossings: usize,
}

impl Check {
    pub fn solid(&self) -> bool {
        *self == Self::default()
    }
}

/// Checks the triangles as they are, after welding equal points and
/// dropping triangles without area or doubled.
pub fn check(points: &[Vec3], triangles: &[[u32; 3]]) -> Check {
    let (points, triangles, _, _) = weld(points, triangles);
    let triangles: Vec<[u32; 3]> = clean(&points, &triangles).into_iter().map(|t| triangles[t]).collect();
    let sides = Sides::new(&triangles);
    let misoriented = (0..triangles.len() as u32)
        .flat_map(|t| sides.neighbours(t).map(move |u| (t, u)))
        .filter(|&(t, u)| run_alike(triangles[t as usize], triangles[u as usize]))
        .count();
    Check {
        open_edges: sides.open.len(),
        non_manifold_edges: sides.non_manifold,
        // Each side counted from both of its triangles.
        misoriented_edges: misoriented / 2,
        crossings: self_intersections(&points, &triangles).len(),
    }
}

/// One point per distinct position among the points the triangles use; -0
/// and 0 are the same. Returns the points, the triangles over them, how
/// many points were merged into another, and how many triangles were
/// dropped for a point that is not a finite number.
pub fn weld(points: &[Vec3], triangles: &[[u32; 3]]) -> (Vec<Vec3>, Vec<[u32; 3]>, usize, usize) {
    let mut ids: HashMap<[u64; 3], u32> = HashMap::new();
    let mut welded = Vec::new();
    let mut id_of: Vec<Option<u32>> = vec![None; points.len()];
    let mut used = 0;
    let mut out = Vec::with_capacity(triangles.len());
    let mut dropped = 0;
    for t in triangles {
        let corner = |p: u32| points.get(p as usize).filter(|p| p.to_array().iter().all(|x| x.is_finite()));
        if t.iter().any(|&p| corner(p).is_none()) {
            dropped += 1;
            continue;
        }
        out.push(t.map(|p| {
            *id_of[p as usize].get_or_insert_with(|| {
                used += 1;
                let point = points[p as usize];
                let key = point.to_array().map(|x| (x + 0.0).to_bits());
                *ids.entry(key).or_insert_with(|| {
                    welded.push(point);
                    welded.len() as u32 - 1
                })
            })
        }));
    }
    let merged = used - welded.len();
    (welded, out, merged, dropped)
}

/// The triangles to keep, in order: without the ones without area and
/// the doubled ones (copies facing the same way become one, copies facing
/// each other cancel).
pub fn clean(points: &[Vec3], triangles: &[[u32; 3]]) -> Vec<usize> {
    // By point set, then facing: rotated to start at the smallest point.
    let mut keyed: Vec<([u32; 3], bool, usize)> = triangles
        .iter()
        .enumerate()
        .filter(|(_, t)| t[0] != t[1] && t[1] != t[2] && t[2] != t[0] && !without_area(points, **t))
        .map(|(i, &t)| {
            let first = (0..3).min_by_key(|&k| t[k]).unwrap();
            let [a, b, c] = [t[first], t[(first + 1) % 3], t[(first + 2) % 3]];
            ([a, b.min(c), b.max(c)], b < c, i)
        })
        .collect();
    keyed.sort_unstable();
    let mut kept = Vec::with_capacity(keyed.len());
    for run in keyed.chunk_by(|x, y| x.0 == y.0) {
        let forward = run.iter().filter(|(_, f, _)| *f).count();
        let backward = run.len() - forward;
        if forward != backward {
            let keep = run.iter().find(|(_, f, _)| *f == (forward > backward)).unwrap();
            kept.push(keep.2);
        }
    }
    kept.sort_unstable();
    kept
}

/// Whether the triangle's points lie on one line, exactly.
fn without_area(points: &[Vec3], triangle: [u32; 3]) -> bool {
    let [a, b, c] = triangle.map(|p| Point::Explicit(points[p as usize]));
    (0..3).all(|axis| orient2d_points(axis, [&a, &b, &c]) == Sign::Zero)
}

/// Most passes of [`separate`], each over the pairs still crossing.
const SEPARATE_PASSES: usize = 4;

/// Moves a point of each crossing pair to a neighbouring coordinate
/// (`steps`: the next value down and up, such as f32's) where that ends the
/// crossing, keeps every triangle at the point with an area and the points
/// apart. Rounding leaves triangles that lie within a rounding step of each
/// other crossing by less than a step. Points must be welded and triangles
/// have an area. Returns the crossings left.
pub fn separate(points: &mut [Vec3], triangles: &[[u32; 3]], steps: impl Fn(f64) -> [f64; 2]) -> usize {
    let mut pairs = self_intersections(points, triangles);
    if pairs.is_empty() {
        return 0;
    }
    let key = |p: Vec3| p.to_array().map(f64::to_bits);
    let mut taken: HashSet<[u64; 3]> = points.iter().map(|&p| key(p)).collect();
    let mut at: HashMap<u32, Vec<usize>> = HashMap::new();
    for (t, triangle) in triangles.iter().enumerate() {
        for &p in triangle {
            at.entry(p).or_default().push(t);
        }
    }
    for _ in 0..SEPARATE_PASSES {
        for &[a, b] in &pairs {
            let (ta, tb) = (triangles[a as usize], triangles[b as usize]);
            if !crosses(points, ta, tb) {
                continue;
            }
            let own = |p: &&u32| !(ta.contains(p) && tb.contains(p));
            'points: for &p in ta.iter().chain(&tb).filter(own) {
                let old = points[p as usize];
                for axis in 0..3 {
                    for value in steps(old.to_array()[axis]) {
                        let mut moved = old.to_array();
                        moved[axis] = value;
                        let moved = Vec3::from(moved);
                        if taken.contains(&key(moved)) {
                            continue;
                        }
                        points[p as usize] = moved;
                        if !crosses(points, ta, tb) && at[&p].iter().all(|&t| !without_area(points, triangles[t])) {
                            taken.remove(&key(old));
                            taken.insert(key(moved));
                            break 'points;
                        }
                        points[p as usize] = old;
                    }
                }
            }
        }
        pairs = self_intersections(points, triangles);
        if pairs.is_empty() {
            break;
        }
    }
    pairs.len()
}

/// How triangles meet at their sides, from the points they join only, so
/// it holds while triangles are turned.
pub struct Sides {
    /// Per triangle, the triangles across its sides where exactly two
    /// meet, in no order, `NONE` for the rest.
    pub across: Vec<[u32; 3]>,
    /// The sides only one triangle has: their points and that triangle.
    pub open: Vec<([u32; 2], u32)>,
    /// Sides more than two triangles have.
    pub non_manifold: usize,
}

impl Sides {
    const NONE: u32 = u32::MAX;

    pub fn new(triangles: &[[u32; 3]]) -> Self {
        // Each side by its points, ascending.
        let mut uses: Vec<(u64, u32)> = Vec::with_capacity(triangles.len() * 3);
        for (t, &[a, b, c]) in triangles.iter().enumerate() {
            for (p, q) in [(a, b), (b, c), (c, a)] {
                uses.push(((u64::from(p.min(q)) << 32) | u64::from(p.max(q)), t as u32));
            }
        }
        uses.sort_unstable();
        let mut sides = Self {
            across: vec![[Self::NONE; 3]; triangles.len()],
            open: Vec::new(),
            non_manifold: 0,
        };
        let mut add = |t: u32, u: u32| {
            let slot = sides.across[t as usize].iter_mut().find(|n| **n == Self::NONE).unwrap();
            *slot = u;
        };
        for run in uses.chunk_by(|x, y| x.0 == y.0) {
            match *run {
                [(key, t)] => sides.open.push(([(key >> 32) as u32, key as u32], t)),
                [(_, t), (_, u)] => {
                    add(t, u);
                    add(u, t);
                }
                _ => sides.non_manifold += 1,
            }
        }
        sides
    }

    pub fn neighbours(&self, t: u32) -> impl Iterator<Item = u32> + '_ {
        self.across[t as usize].iter().copied().filter(|&u| u != Self::NONE)
    }

    /// Whether a side of triangle `t` is open or non-manifold.
    pub fn open_at(&self, t: u32) -> bool {
        self.across[t as usize].contains(&Self::NONE)
    }
}

/// How many rounding units a triangle may rise over its long side and still
/// count as flat.
const FLAT: f64 = 16.0;

/// Flips the long side of each flat triangle, one whose third point lies
/// within `FLAT` rounding units of the line through the other two, with the
/// triangle across it, where that lies in the same face and both triangles
/// the flip makes face its way. Rounding tips a triangle that flat through
/// its neighbours; the flip moves no point, and the surface moves by less
/// than the triangle's height. `unit` is the rounding of the points' largest
/// coordinate. Returns how many were flipped.
pub fn untip(points: &[Vec3], triangles: &mut [Triangle], unit: f64) -> usize {
    let flat = FLAT * unit;
    let corners = |t: &Triangle| t.points.map(|p| points[p as usize]);
    // The flat triangle's long side, from its point `k` on.
    let long_side = |t: &Triangle| -> Option<usize> {
        let c = corners(t);
        let lengths = [0, 1, 2].map(|k| (c[(k + 1) % 3] - c[k]).length());
        let k = (0..3).max_by(|&i, &j| lengths[i].total_cmp(&lengths[j]))?;
        let height = (c[1] - c[0]).cross(c[2] - c[0]).length() / lengths[k];
        // A needle, whose short side is flat too, has no side to flip.
        let shortest = lengths.iter().copied().fold(f64::INFINITY, f64::min);
        (height < flat && shortest >= flat).then_some(k)
    };
    let flats: Vec<usize> = (0..triangles.len()).filter(|&t| long_side(&triangles[t]).is_some()).collect();
    if flats.is_empty() {
        return 0;
    }
    // Only triangles at a flat one's points take part in its flips.
    let mut near: Vec<u32> = flats.iter().flat_map(|&t| triangles[t].points).collect();
    near.sort_unstable();
    near.dedup();
    let mut runs: HashMap<(u32, u32), usize> = HashMap::new();
    for (t, triangle) in triangles.iter().enumerate() {
        let [a, b, c] = triangle.points;
        if [a, b, c].iter().any(|p| near.binary_search(p).is_ok()) {
            runs.extend([((a, b), t), ((b, c), t), ((c, a), t)]);
        }
    }
    let mut flipped = 0;
    for t in flats {
        let Some(k) = long_side(&triangles[t]) else {
            continue;
        };
        let p = triangles[t].points;
        let (a, b, q) = (p[k], p[(k + 1) % 3], p[(k + 2) % 3]);
        let Some(&n) = runs.get(&(b, a)) else {
            continue;
        };
        let w = *triangles[n].points.iter().find(|&&x| x != a && x != b).unwrap();
        if triangles[n].face != triangles[t].face || runs.contains_key(&(q, w)) || runs.contains_key(&(w, q)) {
            continue;
        }
        let at = |i: u32| points[i as usize];
        // Both triangles together: a flat neighbour's own normal is noise.
        let facing = (at(b) - at(a)).cross(at(q) - at(a)) + (at(a) - at(b)).cross(at(w) - at(b));
        let made = [[a, w, q], [w, b, q]];
        if made.iter().any(|&[x, y, z]| (at(y) - at(x)).cross(at(z) - at(x)).dot(facing) <= 0.0) {
            continue;
        }
        for u in [t, n] {
            let [x, y, z] = triangles[u].points;
            for side in [(x, y), (y, z), (z, x)] {
                runs.remove(&side);
            }
        }
        for (u, points) in [(t, made[0]), (n, made[1])] {
            triangles[u].points = points;
            let [x, y, z] = points;
            runs.extend([((x, y), u), ((y, z), u), ((z, x), u)]);
        }
        flipped += 1;
    }
    flipped
}

/// The rounding unit of points whose coordinates are numbers with `epsilon`
/// (`f64::EPSILON`, `f32::EPSILON`): its size at the largest coordinate.
pub fn rounding_unit(points: &[Vec3], epsilon: f64) -> f64 {
    let largest = points.iter().flat_map(|p| p.to_array()).fold(0.0, |m: f64, x| m.max(x.abs()));
    largest * epsilon
}

/// Whether `triangle` runs from `p` to `q`.
pub fn runs(triangle: [u32; 3], p: u32, q: u32) -> bool {
    let [a, b, c] = triangle;
    [(a, b), (b, c), (c, a)].contains(&(p, q))
}

/// Whether neighbours `t` and `u` run their common side the same way.
pub fn run_alike(t: [u32; 3], u: [u32; 3]) -> bool {
    let e = (0..3).find(|&e| u.contains(&t[e]) && u.contains(&t[(e + 1) % 3])).unwrap();
    runs(u, t[e], t[(e + 1) % 3])
}

//! Triangles over points before they are a mesh: welded, cleaned, how they
//! meet at their sides, and whether they bound a solid.

use std::collections::HashMap;

use super::self_intersect::self_intersections;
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
    let flat = |[a, b, c]: [u32; 3]| {
        let [a, b, c] = [a, b, c].map(|p| Point::Explicit(points[p as usize]));
        (0..3).all(|axis| orient2d_points(axis, [&a, &b, &c]) == Sign::Zero)
    };
    // By point set, then facing: rotated to start at the smallest point.
    let mut keyed: Vec<([u32; 3], bool, usize)> = triangles
        .iter()
        .enumerate()
        .filter(|(_, t)| t[0] != t[1] && t[1] != t[2] && t[2] != t[0] && !flat(**t))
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

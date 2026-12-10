//! A mesh from triangles read from a file: points welded, degenerate and
//! doubled triangles dropped, each shell oriented consistently and outward,
//! small holes closed, and the triangles split into faces where they meet
//! at an angle. What cannot be repaired is reported, and the mesh is kept
//! as it is.

use std::collections::HashMap;

use super::bvh::{Aabb, Bvh};
use super::inside::contains;
use super::{Face, Mesh, Surface, Triangle};
use crate::math::Vec3;
use crate::math::predicates::{Point, Sign, orient2d_points, orient3d};

/// A hole with more edges than this is left open: closing it would invent
/// a surface the file does not have.
const MAX_HOLE_EDGES: usize = 32;

/// What the import found and did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Points that were the same as an earlier one.
    pub welded: usize,
    /// Triangles without area, doubled ones, and ones with a point that is
    /// not a finite number.
    pub dropped: usize,
    /// Triangles turned to face the way their neighbours do, or outward.
    pub flipped: usize,
    pub holes_closed: usize,
    /// Edges with a triangle on one side only, after closing holes.
    pub open_edges: usize,
    /// Edges with more than two triangles.
    pub non_manifold_edges: usize,
    /// A shell whose triangles cannot all face the same way (a Möbius strip).
    pub non_orientable: bool,
}

impl Report {
    /// Whether the mesh is closed and consistently oriented, so booleans
    /// can take it.
    pub fn closed(&self) -> bool {
        self.open_edges == 0 && self.non_manifold_edges == 0 && !self.non_orientable
    }
}

/// Builds the mesh of `triangles` over `points`, faces split where
/// neighbouring triangles' normals differ by more than `angle` radians.
pub fn import(points: &[Vec3], triangles: &[[u32; 3]], angle: f64) -> (Mesh, Report) {
    let mut report = Report::default();
    let (mut points, triangles) = weld(points, triangles, &mut report);
    let mut triangles = clean(&points, triangles, &mut report);
    orient(&points, &mut triangles, &mut report);
    close_holes(&mut points, &mut triangles, &mut report);
    let sides = Sides::new(&triangles);
    report.open_edges = sides.count(|n| n == 1);
    report.non_manifold_edges = sides.count(|n| n > 2);
    let (triangles, faces) = split(&points, &triangles, &sides, angle);
    (Mesh::new(points, triangles, faces), report)
}

/// One point per distinct position; -0 and 0 are the same.
fn weld(points: &[Vec3], triangles: &[[u32; 3]], report: &mut Report) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let mut ids: HashMap<[u64; 3], u32> = HashMap::new();
    let mut welded = Vec::new();
    let mut id_of = Vec::with_capacity(points.len());
    for &p in points {
        if !p.to_array().iter().all(|x| x.is_finite()) {
            id_of.push(None);
            continue;
        }
        let key = p.to_array().map(|x| (x + 0.0).to_bits());
        let next = welded.len() as u32;
        let id = *ids.entry(key).or_insert(next);
        if id == next {
            welded.push(p);
        }
        id_of.push(Some(id));
    }
    let used = id_of.iter().flatten().count();
    let mut out = Vec::with_capacity(triangles.len());
    for t in triangles {
        match t.map(|p| id_of.get(p as usize).copied().flatten()) {
            [Some(a), Some(b), Some(c)] => out.push([a, b, c]),
            _ => report.dropped += 1,
        }
    }
    report.welded = used - welded.len();
    (welded, out)
}

/// Drops triangles without area, and doubled ones: copies facing the same
/// way become one, copies facing each other cancel.
fn clean(points: &[Vec3], triangles: Vec<[u32; 3]>, report: &mut Report) -> Vec<[u32; 3]> {
    let before = triangles.len();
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
    let out: Vec<[u32; 3]> = kept.into_iter().map(|i| triangles[i]).collect();
    report.dropped += before - out.len();
    out
}

/// Each undirected triangle side with the triangles that use it.
struct Sides {
    /// (side, triangle, whether the triangle runs from its smaller point),
    /// sorted by side.
    uses: Vec<(u64, u32, bool)>,
}

impl Sides {
    fn new(triangles: &[[u32; 3]]) -> Self {
        let mut uses = Vec::with_capacity(triangles.len() * 3);
        for (i, &[a, b, c]) in triangles.iter().enumerate() {
            for (p, q) in [(a, b), (b, c), (c, a)] {
                let key = (u64::from(p.min(q)) << 32) | u64::from(p.max(q));
                uses.push((key, i as u32, p < q));
            }
        }
        uses.sort_unstable();
        Self { uses }
    }

    fn runs(&self) -> impl Iterator<Item = &[(u64, u32, bool)]> {
        self.uses.chunk_by(|x, y| x.0 == y.0)
    }

    fn count(&self, uses: impl Fn(usize) -> bool) -> usize {
        self.runs().filter(|run| uses(run.len())).count()
    }

    /// Per triangle, the neighbours across its manifold sides, and whether
    /// each runs that side the same way.
    fn neighbours(&self, triangles: usize) -> Vec<Vec<(u32, bool)>> {
        let mut neighbours = vec![Vec::new(); triangles];
        for run in self.runs() {
            if let [(_, t, a), (_, u, b)] = *run {
                neighbours[t as usize].push((u, a == b));
                neighbours[u as usize].push((t, a == b));
            }
        }
        neighbours
    }
}

/// A shell: triangles joined through manifold sides.
struct Shell {
    triangles: Vec<u32>,
    /// It has no open or non-manifold side.
    closed: bool,
}

/// Turns triangles to face the way the first of their shell does, then
/// each closed shell outward: a shell inside an odd number of others
/// bounds a cavity and faces inward.
fn orient(points: &[Vec3], triangles: &mut [[u32; 3]], report: &mut Report) {
    let before = triangles.to_vec();
    let sides = Sides::new(triangles);
    let neighbours = sides.neighbours(triangles.len());
    let mut open = vec![false; triangles.len()];
    for run in sides.runs().filter(|run| run.len() != 2) {
        for &(_, t, _) in run {
            open[t as usize] = true;
        }
    }
    let mut flip: Vec<Option<bool>> = vec![None; triangles.len()];
    let mut shells = Vec::new();
    for seed in 0..triangles.len() {
        if flip[seed].is_some() {
            continue;
        }
        flip[seed] = Some(false);
        let mut shell = Shell {
            triangles: vec![seed as u32],
            closed: true,
        };
        let mut next = 0;
        while let Some(&t) = shell.triangles.get(next) {
            next += 1;
            shell.closed &= !open[t as usize];
            let flipped = flip[t as usize].unwrap();
            for &(u, same) in &neighbours[t as usize] {
                // Neighbours facing alike run their common side opposite ways.
                let wanted = flipped ^ same;
                match flip[u as usize] {
                    None => {
                        flip[u as usize] = Some(wanted);
                        shell.triangles.push(u);
                    }
                    Some(f) => report.non_orientable |= f != wanted,
                }
            }
        }
        shells.push(shell);
    }
    for (t, flip) in triangles.iter_mut().zip(&flip) {
        if flip.unwrap() {
            t.swap(1, 2);
        }
    }

    let volume = |shell: &Shell| -> f64 {
        let corner = |t: u32| triangles[t as usize].map(|p| points[p as usize]);
        shell.triangles.iter().map(|&t| corner(t)).map(|[a, b, c]| a.dot(b.cross(c))).sum()
    };
    let closed: Vec<usize> = (0..shells.len()).filter(|&s| shells[s].closed).collect();
    let mut outward: Vec<bool> = vec![true; shells.len()];
    if closed.len() > 1 && !report.non_orientable {
        let meshes: Vec<(Mesh, Bvh)> = closed
            .iter()
            .map(|&s| {
                let mesh = shell_mesh(points, triangles, &shells[s]);
                let boxes: Vec<Aabb> = (0..mesh.triangles.len() as u32).map(|t| Aabb::around(mesh.corners(t))).collect();
                (mesh, Bvh::new(&boxes))
            })
            .collect();
        for (i, &s) in closed.iter().enumerate() {
            let around = (0..closed.len()).filter(|&j| j != i).filter(|&j| {
                let (mesh, tree) = &meshes[j];
                // A point of the shell not on the other's surface.
                shells[s].triangles.iter().find_map(|&t| {
                    let [a, b, c] = triangles[t as usize].map(|p| points[p as usize]);
                    contains(mesh, tree, (a + b + c) * (1.0 / 3.0))
                }) == Some(true)
            });
            outward[s] = around.count() % 2 == 0;
        }
    }
    let volumes: Vec<f64> = closed.iter().map(|&s| volume(&shells[s])).collect();
    for (&s, volume) in closed.iter().zip(volumes) {
        if (volume > 0.0) != outward[s] {
            for &t in &shells[s].triangles {
                triangles[t as usize].swap(1, 2);
            }
        }
    }
    report.flipped = triangles.iter().zip(&before).filter(|(t, b)| t != b).count();
}

/// A shell's triangles as a mesh of one face, for the containment test.
fn shell_mesh(points: &[Vec3], triangles: &[[u32; 3]], shell: &Shell) -> Mesh {
    let triangles = shell.triangles.iter().map(|&t| Triangle { points: triangles[t as usize], face: 0 }).collect();
    let face = Face { surface: Surface::Freeform };
    Mesh::new(points.to_vec(), triangles, vec![face])
}

/// Closes each hole of at most `MAX_HOLE_EDGES` edges in a shell that faces
/// one way: a triangle for three edges, else a fan around its centre.
fn close_holes(points: &mut Vec<Vec3>, triangles: &mut Vec<[u32; 3]>, report: &mut Report) {
    if report.non_orientable {
        return;
    }
    let sides = Sides::new(triangles);
    if sides.count(|n| n > 2) > 0 {
        return;
    }
    // A hole runs its sides opposite to the triangles at them.
    let mut next: HashMap<u32, Vec<u32>> = HashMap::new();
    for run in sides.runs().filter(|run| run.len() == 1) {
        let (key, t, _) = run[0];
        let [a, b, c] = triangles[t as usize];
        let (p, q) = ((key >> 32) as u32, key as u32);
        let runs_pq = [(a, b), (b, c), (c, a)].contains(&(p, q));
        let (from, to) = if runs_pq { (q, p) } else { (p, q) };
        next.entry(from).or_default().push(to);
    }
    let mut starts: Vec<u32> = next.keys().copied().collect();
    starts.sort_unstable();
    for start in starts {
        let mut hole = vec![start];
        let mut at = start;
        let closed = loop {
            match next.get(&at).map(Vec::as_slice) {
                Some(&[to]) if to == start => break true,
                Some(&[to]) if hole.len() < MAX_HOLE_EDGES && !hole.contains(&to) => {
                    hole.push(to);
                    at = to;
                }
                _ => break false,
            }
        };
        if !closed {
            continue;
        }
        for p in &hole {
            next.remove(p);
        }
        if let [a, b, c] = hole[..] {
            triangles.push([a, b, c]);
        } else {
            let sum = hole.iter().fold(Vec3::ZERO, |s, &p| s + points[p as usize]);
            let center = points.len() as u32;
            points.push(sum * (1.0 / hole.len() as f64));
            for (i, &p) in hole.iter().enumerate() {
                triangles.push([center, p, hole[(i + 1) % hole.len()]]);
            }
        }
        report.holes_closed += 1;
    }
}

/// Faces of triangles joined across sides where their normals differ by at
/// most `angle`; a face whose points lie exactly in one plane is planar.
fn split(points: &[Vec3], triangles: &[[u32; 3]], sides: &Sides, angle: f64) -> (Vec<Triangle>, Vec<Face>) {
    let corner = |t: u32| triangles[t as usize].map(|p| points[p as usize]);
    let normal = |t: u32| {
        let [a, b, c] = corner(t);
        (b - a).cross(c - a).normalize()
    };
    let neighbours = sides.neighbours(triangles.len());
    let cos = angle.cos();
    let mut face_of: Vec<Option<u32>> = vec![None; triangles.len()];
    let mut faces = Vec::new();
    for seed in 0..triangles.len() as u32 {
        if face_of[seed as usize].is_some() {
            continue;
        }
        let face = faces.len() as u32;
        face_of[seed as usize] = Some(face);
        let mut members = vec![seed];
        let mut next = 0;
        while let Some(&t) = members.get(next) {
            next += 1;
            for &(u, _) in &neighbours[t as usize] {
                if face_of[u as usize].is_none() && normal(t).dot(normal(u)) >= cos {
                    face_of[u as usize] = Some(face);
                    members.push(u);
                }
            }
        }
        let [a, b, c] = corner(seed);
        let planar = members.iter().all(|&t| corner(t).iter().all(|&p| orient3d(a, b, c, p) == Sign::Zero));
        let surface = match planar {
            true => Surface::Plane { origin: a, normal: normal(seed) },
            false => Surface::Freeform,
        };
        faces.push(Face { surface });
    }
    let triangles = triangles
        .iter()
        .zip(face_of)
        .map(|(&points, face)| Triangle { points, face: face.unwrap() })
        .collect();
    (triangles, faces)
}

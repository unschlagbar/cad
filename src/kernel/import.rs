//! A mesh from triangles read from a file: points welded, degenerate and
//! doubled triangles dropped, each shell oriented consistently, small holes
//! closed, each closed shell turned outward, shells that cross each other
//! united, shells inside others turned inward as cavities, and the
//! triangles split into faces where they meet at an angle. What cannot be
//! repaired is reported, and the mesh is kept as it is.

use std::collections::HashMap;

use std::sync::atomic::AtomicBool;

use super::boolean::{Csg, Operand, evaluate};
use super::bvh::{Aabb, Bvh};
use super::inside::contains;
use super::mesh_index::MeshIndex;
use super::self_intersect::self_intersections;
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
    /// Pairs of triangles that crossed or touched each other.
    pub crossings: usize,
    /// Shells united into one where they crossed each other.
    pub united: usize,
    /// Crossings left: within one shell, or between shells that could not
    /// be united.
    pub crossings_left: usize,
}

impl Report {
    /// Whether the mesh bounds a solid: closed, consistently oriented and
    /// free of crossings, so booleans can take it.
    pub fn solid(&self) -> bool {
        self.open_edges == 0 && self.non_manifold_edges == 0 && !self.non_orientable && self.crossings_left == 0
    }
}

/// Builds the mesh of `triangles` over `points`, faces split where
/// neighbouring triangles' normals differ by more than `angle` radians.
pub fn import(points: &[Vec3], triangles: &[[u32; 3]], angle: f64) -> (Mesh, Report) {
    let mut report = Report::default();
    let (points, triangles, welded, dropped) = weld(points, triangles);
    report.welded = welded;
    report.dropped = dropped;
    let kept = clean(&points, &triangles);
    report.dropped += triangles.len() - kept.len();
    let mut soup = Soup {
        triangles: kept.iter().map(|&t| triangles[t]).collect(),
        turned: vec![Some(false); kept.len()],
        points,
    };
    let mut sides = Sides::new(&soup.triangles);
    let mut shells = orient(&mut soup, &sides, &mut report);
    if !report.non_orientable {
        if close_holes(&mut soup, &sides, &mut report) {
            sides = Sides::new(&soup.triangles);
            shells = orient(&mut soup, &sides, &mut report);
        }
        outward(&mut soup, &shells);
        if unite(&mut soup, &shells, &mut report) {
            sides = Sides::new(&soup.triangles);
            shells = orient(&mut soup, &sides, &mut report);
        }
        nest(&mut soup, &shells);
    } else {
        report.crossings = self_intersections(&soup.points, &soup.triangles).len();
        report.crossings_left = report.crossings;
    }
    report.flipped = soup.turned.iter().filter(|&&t| t == Some(true)).count();
    report.open_edges = sides.open.len();
    report.non_manifold_edges = sides.non_manifold;
    let (triangles, faces) = split(&soup.points, &soup.triangles, &sides, angle);
    (Mesh::new(soup.points, triangles, faces), report)
}

/// The triangles being repaired, each with whether it is turned against the
/// file, or `None` for one the import made.
struct Soup {
    points: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    turned: Vec<Option<bool>>,
}

impl Soup {
    fn flip(&mut self, t: u32) {
        self.triangles[t as usize].swap(1, 2);
        if let Some(turned) = &mut self.turned[t as usize] {
            *turned = !*turned;
        }
    }

    fn corners(&self, t: u32) -> [Vec3; 3] {
        self.triangles[t as usize].map(|p| self.points[p as usize])
    }

    /// Six times the volume a closed shell bounds, positive when it faces out.
    fn volume(&self, shell: &Shell) -> f64 {
        shell.triangles.iter().map(|&t| self.corners(t)).map(|[a, b, c]| a.dot(b.cross(c))).sum()
    }
}

/// One point per distinct position among the points the triangles use; -0
/// and 0 are the same. Returns the points, the triangles over them, how
/// many points were merged into another, and how many triangles were
/// dropped for a point that is not a finite number.
fn weld(points: &[Vec3], triangles: &[[u32; 3]]) -> (Vec<Vec3>, Vec<[u32; 3]>, usize, usize) {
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
fn clean(points: &[Vec3], triangles: &[[u32; 3]]) -> Vec<usize> {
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
struct Sides {
    /// Per triangle, the triangles across its sides where exactly two
    /// meet, in no order, `NONE` for the rest.
    across: Vec<[u32; 3]>,
    /// The sides only one triangle has: their points and that triangle.
    open: Vec<([u32; 2], u32)>,
    /// Sides more than two triangles have.
    non_manifold: usize,
}

impl Sides {
    const NONE: u32 = u32::MAX;

    fn new(triangles: &[[u32; 3]]) -> Self {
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

    fn neighbours(&self, t: u32) -> impl Iterator<Item = u32> + '_ {
        self.across[t as usize].iter().copied().filter(|&u| u != Self::NONE)
    }

    /// Whether a side of triangle `t` is open or non-manifold.
    fn open_at(&self, t: u32) -> bool {
        self.across[t as usize].contains(&Self::NONE)
    }
}

/// Whether `triangle` runs from `p` to `q`.
fn runs(triangle: [u32; 3], p: u32, q: u32) -> bool {
    let [a, b, c] = triangle;
    [(a, b), (b, c), (c, a)].contains(&(p, q))
}

/// Whether neighbours `t` and `u` run their common side the same way.
fn run_alike(t: [u32; 3], u: [u32; 3]) -> bool {
    let e = (0..3).find(|&e| u.contains(&t[e]) && u.contains(&t[(e + 1) % 3])).unwrap();
    runs(u, t[e], t[(e + 1) % 3])
}

/// A shell: triangles joined through manifold sides.
struct Shell {
    triangles: Vec<u32>,
    /// It has no open or non-manifold side.
    closed: bool,
}

/// Turns triangles to face the way the first of their shell does, and
/// returns the shells.
fn orient(soup: &mut Soup, sides: &Sides, report: &mut Report) -> Vec<Shell> {
    let triangles = &soup.triangles;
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
            shell.closed &= !sides.open_at(t);
            let flipped = flip[t as usize].unwrap();
            for u in sides.neighbours(t) {
                // Neighbours facing alike run their common side opposite ways.
                let wanted = flipped ^ run_alike(triangles[t as usize], triangles[u as usize]);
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
    for (t, flip) in flip.into_iter().enumerate() {
        if flip.unwrap() {
            soup.flip(t as u32);
        }
    }
    shells
}

/// Turns each closed shell to face outward.
fn outward(soup: &mut Soup, shells: &[Shell]) {
    for shell in shells.iter().filter(|shell| shell.closed) {
        if soup.volume(shell) < 0.0 {
            for &t in &shell.triangles {
                soup.flip(t);
            }
        }
    }
}

/// Unites the closed shells that cross each other into one, through the
/// boolean arrangement. Returns whether it changed the triangles.
fn unite(soup: &mut Soup, shells: &[Shell], report: &mut Report) -> bool {
    let crossings = self_intersections(&soup.points, &soup.triangles);
    report.crossings = crossings.len();
    if crossings.is_empty() {
        return false;
    }
    let mut shell_of = vec![0; soup.triangles.len()];
    for (s, shell) in shells.iter().enumerate() {
        for &t in &shell.triangles {
            shell_of[t as usize] = s;
        }
    }
    // A shell crossing itself cannot be an operand; one that is not closed neither.
    let mut usable: Vec<bool> = shells.iter().map(|shell| shell.closed).collect();
    let mut crossing = vec![false; shells.len()];
    for &[a, b] in &crossings {
        let (sa, sb) = (shell_of[a as usize], shell_of[b as usize]);
        if sa == sb {
            usable[sa] = false;
        }
        crossing[sa] = true;
        crossing[sb] = true;
    }
    let united: Vec<usize> = (0..shells.len()).filter(|&s| crossing[s] && usable[s]).collect();
    // Only shells that cross another usable one change.
    let pairs_left = |united: &[usize]| {
        crossings
            .iter()
            .filter(|[a, b]| {
                let (sa, sb) = (shell_of[*a as usize], shell_of[*b as usize]);
                sa == sb || !united.contains(&sa) || !united.contains(&sb)
            })
            .count()
    };
    if united.len() < 2 {
        report.crossings_left = crossings.len();
        return false;
    }
    let meshes: Vec<(Mesh, MeshIndex)> = united
        .iter()
        .map(|&s| {
            let mesh = shell_mesh(&soup.points, &soup.triangles, &shells[s]);
            let index = MeshIndex::new(&mesh);
            (mesh, index)
        })
        .collect();
    let operands: Vec<Operand> = meshes.iter().map(|(mesh, index)| Operand { mesh, index }).collect();
    let csg = (1..operands.len()).fold(Csg::Operand(0), |csg, i| Csg::union(csg, Csg::Operand(i)));
    let Ok(result) = evaluate(&operands, &csg, &AtomicBool::new(false)) else {
        report.crossings_left = crossings.len();
        return false;
    };
    report.crossings_left = pairs_left(&united);
    report.united = united.len();

    let mut gone = vec![false; soup.triangles.len()];
    for &s in &united {
        for &t in &shells[s].triangles {
            gone[t as usize] = true;
        }
    }
    let offset = soup.points.len() as u32;
    let mut triangles = Vec::with_capacity(soup.triangles.len());
    let mut turned = Vec::with_capacity(soup.triangles.len());
    for t in (0..soup.triangles.len()).filter(|&t| !gone[t]) {
        triangles.push(soup.triangles[t]);
        turned.push(soup.turned[t]);
    }
    for triangle in &result.triangles {
        triangles.push(triangle.points.map(|p| p + offset));
        turned.push(None);
    }
    let mut points = std::mem::take(&mut soup.points);
    points.extend_from_slice(&result.points);
    // The result's rounded points may fall on points of the shells left as they were.
    let (points, triangles, _, _) = weld(&points, &triangles);
    let kept = clean(&points, &triangles);
    soup.points = points;
    soup.triangles = kept.iter().map(|&t| triangles[t]).collect();
    soup.turned = kept.iter().map(|&t| turned[t]).collect();
    true
}

/// Turns each closed shell inside an odd number of others inward: it bounds
/// a cavity. Shells must not cross each other.
fn nest(soup: &mut Soup, shells: &[Shell]) {
    let closed: Vec<&Shell> = shells.iter().filter(|shell| shell.closed).collect();
    if closed.len() < 2 {
        return;
    }
    let bounds: Vec<Aabb> = closed
        .iter()
        .map(|shell| shell.triangles.iter().fold(Aabb::EMPTY, |b, &t| b.union(&Aabb::around(soup.corners(t)))))
        .collect();
    // Built when a shell might hold another.
    let mut meshes: Vec<Option<(Mesh, Bvh)>> = (0..closed.len()).map(|_| None).collect();
    let mut cavities = Vec::new();
    for i in 0..closed.len() {
        let mut around = 0;
        for j in (0..closed.len()).filter(|&j| j != i && bounds[j].holds(&bounds[i])) {
            let (mesh, tree) = meshes[j].get_or_insert_with(|| {
                let mesh = shell_mesh(&soup.points, &soup.triangles, closed[j]);
                let boxes: Vec<Aabb> = (0..mesh.triangles.len() as u32).map(|t| Aabb::around(mesh.corners(t))).collect();
                let tree = Bvh::new(&boxes);
                (mesh, tree)
            });
            // A point of the shell not on the other's surface.
            let inside = closed[i].triangles.iter().find_map(|&t| {
                let [a, b, c] = soup.corners(t);
                contains(mesh, tree, (a + b + c) * (1.0 / 3.0))
            });
            around += usize::from(inside == Some(true));
        }
        if around % 2 == 1 {
            cavities.push(i);
        }
    }
    for i in cavities {
        for &t in &closed[i].triangles {
            soup.flip(t);
        }
    }
}

/// A shell's triangles as a mesh of one face over only its own points.
fn shell_mesh(points: &[Vec3], triangles: &[[u32; 3]], shell: &Shell) -> Mesh {
    let mut ids: HashMap<u32, u32> = HashMap::new();
    let mut own = Vec::new();
    let triangles = shell
        .triangles
        .iter()
        .map(|&t| Triangle {
            points: triangles[t as usize].map(|p| {
                *ids.entry(p).or_insert_with(|| {
                    own.push(points[p as usize]);
                    own.len() as u32 - 1
                })
            }),
            face: 0,
        })
        .collect();
    Mesh::new(own, triangles, vec![Face { surface: Surface::Freeform }])
}

/// Closes each hole of at most `MAX_HOLE_EDGES` edges in a shell that faces
/// one way: a triangle for three edges, else a fan around its centre.
fn close_holes(soup: &mut Soup, sides: &Sides, report: &mut Report) -> bool {
    let Soup { points, triangles, turned } = soup;
    if sides.non_manifold > 0 {
        return false;
    }
    // A hole runs its sides opposite to the triangles at them.
    let mut next: HashMap<u32, Vec<u32>> = HashMap::new();
    for &([p, q], t) in &sides.open {
        let (from, to) = if runs(triangles[t as usize], p, q) { (q, p) } else { (p, q) };
        next.entry(from).or_default().push(to);
    }
    let mut any = false;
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
        let before = triangles.len();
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
        turned.resize(turned.len() + triangles.len() - before, None);
        report.holes_closed += 1;
        any = true;
    }
    any
}

/// Faces of triangles joined across sides where their normals differ by at
/// most `angle`; a face whose points lie exactly in one plane is planar.
fn split(points: &[Vec3], triangles: &[[u32; 3]], sides: &Sides, angle: f64) -> (Vec<Triangle>, Vec<Face>) {
    let corner = |t: u32| triangles[t as usize].map(|p| points[p as usize]);
    let normal = |t: u32| {
        let [a, b, c] = corner(t);
        (b - a).cross(c - a).normalize()
    };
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
            for u in sides.neighbours(t) {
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

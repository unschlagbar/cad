//! Booleans of closed meshes, decided exactly: a mesh arrangement after
//! Cherchi, Pellacini, Attene, Livesu, "Interactive and Robust Mesh
//! Booleans" (2022). All operands of a CSG expression go into one
//! arrangement: triangles that meet are split along where they meet, each
//! piece is found inside or outside every other mesh, and a piece stays when
//! the expression differs in front of it and behind it. Every intersection
//! point is an exact construction from input points (an edge crossing a
//! plane, three planes meeting); the result's points are rounded once, so a
//! result must never be the input of another boolean: evaluate the whole
//! expression from its operands instead.
//!
//! Each operand must be closed, consistently oriented (counter-clockwise
//! from outside) and free of self-intersections. The result's faces are the
//! operands' faces in order, with their surfaces.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};

use super::bvh::Aabb;
use super::cdt::Triangulation;
use super::inside::contains;
use super::intersect::{Contact, Feature, intersect};
use super::mesh_index::MeshIndex;
use super::soup::{rounding_unit, untip};
use super::{Face, Mesh, Triangle};
use crate::math::Vec3;
use crate::math::predicates::{Point, Sign, compare_on, orient2d_points, orient3d, orient3d_points};

/// An expression over operands, by their index.
#[derive(Clone, Debug, PartialEq)]
pub enum Csg {
    Operand(usize),
    Union(Box<Csg>, Box<Csg>),
    /// The first without the second.
    Difference(Box<Csg>, Box<Csg>),
    Intersection(Box<Csg>, Box<Csg>),
}

impl Csg {
    pub fn union(a: Csg, b: Csg) -> Self {
        Self::Union(Box::new(a), Box::new(b))
    }

    pub fn difference(a: Csg, b: Csg) -> Self {
        Self::Difference(Box::new(a), Box::new(b))
    }

    pub fn intersection(a: Csg, b: Csg) -> Self {
        Self::Intersection(Box::new(a), Box::new(b))
    }

    /// Whether operand `operand` is subtracted: the second of an odd number
    /// of differences on its way up. Its surface then bounds the result
    /// from outside it, so its kept faces face the other way.
    pub fn subtracted(&self, operand: usize) -> bool {
        match self {
            Csg::Operand(_) => false,
            Csg::Union(a, b) | Csg::Intersection(a, b) => match a.contains(operand) {
                true => a.subtracted(operand),
                false => b.subtracted(operand),
            },
            Csg::Difference(a, b) => match a.contains(operand) {
                true => a.subtracted(operand),
                false => !b.subtracted(operand),
            },
        }
    }

    fn contains(&self, operand: usize) -> bool {
        match self {
            Csg::Operand(i) => *i == operand,
            Csg::Union(a, b) | Csg::Difference(a, b) | Csg::Intersection(a, b) => {
                a.contains(operand) || b.contains(operand)
            }
        }
    }

    /// Whether a point inside exactly the operands marked in `inside` is in the result.
    fn holds(&self, inside: &[bool]) -> bool {
        match self {
            Csg::Operand(i) => inside[*i],
            Csg::Union(a, b) => a.holds(inside) || b.holds(inside),
            Csg::Difference(a, b) => a.holds(inside) && !b.holds(inside),
            Csg::Intersection(a, b) => a.holds(inside) && b.holds(inside),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// A part of a surface could not be found inside or outside another mesh.
    Unclassified,
    /// The caller set the stop flag.
    Stopped,
}

/// Where a piece of one operand's surface lies against another operand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Relation {
    Unknown,
    Inside,
    Outside,
    /// On the other surface, facing the same way.
    Same,
    /// On the other surface, facing the other way.
    Opposite,
}

/// An operand: a mesh and its index, which is kept while the mesh does not
/// change, so a drag that changes only the other operands does not rebuild it.
#[derive(Clone, Copy)]
pub struct Operand<'a> {
    pub mesh: &'a Mesh,
    pub index: &'a MeshIndex,
}

/// The result of `csg` over `operands`. Only the triangles that meet
/// another operand are split; the others are labelled by the connected
/// stretch of surface they lie in, and copied. Gives up with
/// `Error::Stopped` soon after `stop` is set.
pub fn evaluate(operands: &[Operand], csg: &Csg, stop: &AtomicBool) -> Result<Mesh, Error> {
    let check = || match stop.load(Ordering::Relaxed) {
        true => Err(Error::Stopped),
        false => Ok(()),
    };
    let mut arrangement = Arrangement::new(operands);
    arrangement.find_contacts();
    check()?;
    arrangement.add_crossings();
    arrangement.merge_equal_points();
    arrangement.spread_border_points();
    check()?;
    let n = operands.len();
    let mut kept = Vec::new();
    for m in 0..n {
        let mut parts = arrangement.split(m, stop)?;
        arrangement.label(m, &mut parts)?;
        check()?;
        let mut keep = |ids: [u32; 3], face: u32, relations: &[Relation]| {
            // A stretch of surface shared by several operands comes from the first.
            if relations[..m].iter().any(|r| matches!(r, Relation::Same | Relation::Opposite)) {
                return;
            }
            let sides = |k: usize| match relations[k] {
                _ if k == m => (false, true),
                Relation::Inside => (true, true),
                Relation::Outside => (false, false),
                Relation::Same => (false, true),
                Relation::Opposite => (true, false),
                Relation::Unknown => unreachable!("every part is labelled"),
            };
            let (front, back): (Vec<bool>, Vec<bool>) = (0..n).map(sides).unzip();
            let (front, back) = (csg.holds(&front), csg.holds(&back));
            if front != back {
                let [x, y, z] = ids;
                // The result's surface faces out of it.
                kept.push((if back { [x, y, z] } else { [x, z, y] }, face));
            }
        };
        let mesh = operands[m].mesh;
        for (t, triangle) in mesh.triangles.iter().enumerate() {
            if !parts.split[t] {
                let ids = arrangement.corner_roots(m, t as u32);
                keep(ids, parts.face_offset + triangle.face, &parts.whole[t * n..(t + 1) * n]);
            }
        }
        for piece in &parts.pieces {
            keep(piece.ids, piece.face, &piece.relations);
        }
    }
    Ok(arrangement.assemble(kept, csg))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Op {
    Union,
    /// The first operand without the second.
    Difference,
    Intersection,
}

/// `op` of two operands.
pub fn boolean(a: Operand, b: Operand, op: Op) -> Result<Mesh, Error> {
    let (x, y) = (Csg::Operand(0), Csg::Operand(1));
    let csg = match op {
        Op::Union => Csg::union(x, y),
        Op::Difference => Csg::difference(x, y),
        Op::Intersection => Csg::intersection(x, y),
    };
    evaluate(&[a, b], &csg, &AtomicBool::new(false))
}

/// A triangle of an operand, by the operand's index and its own.
type TriId = (usize, u32);

/// Where a triangle meets a triangle of another operand, along the line
/// where its plane meets `line`.
#[derive(Clone, Debug)]
struct Segment {
    ends: [u32; 2],
    source: TriId,
    line: [Vec3; 3],
}

/// What lies on one triangle of an operand.
#[derive(Default)]
struct Work {
    points: Vec<u32>,
    segments: Vec<Segment>,
    /// Triangles of other operands in its plane that it overlaps.
    coplanar: Vec<TriId>,
}

/// A triangle of the result's candidates cut from a triangle of an
/// operand: ids of its points, its face in the result, and where it lies
/// against each operand.
struct Piece {
    ids: [u32; 3],
    face: u32,
    /// The operand's triangle it was cut from.
    source: u32,
    relations: Vec<Relation>,
}

/// An operand's surface in the arrangement: its triangles that were split,
/// as pieces, and the others whole.
struct Parts {
    /// Per triangle: whether it was split.
    split: Vec<bool>,
    pieces: Vec<Piece>,
    /// Each piece's directed edges.
    edges: HashMap<(u32, u32), usize>,
    /// Per whole triangle `t`, at `t * n + k`: where it lies against operand `k`.
    whole: Vec<Relation>,
    /// The result's index of the operand's first face.
    face_offset: u32,
}

/// A connected stretch of an operand's surface is found through its parts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Whole(u32),
    Piece(usize),
}

impl Parts {
    fn relation(&self, part: Part, k: usize, n: usize) -> Relation {
        match part {
            Part::Whole(t) => self.whole[t as usize * n + k],
            Part::Piece(i) => self.pieces[i].relations[k],
        }
    }

    fn set_relation(&mut self, part: Part, k: usize, n: usize, relation: Relation) {
        match part {
            Part::Whole(t) => self.whole[t as usize * n + k] = relation,
            Part::Piece(i) => self.pieces[i].relations[k] = relation,
        }
    }
}

/// Identifies an intersection point by what makes it, so the same point
/// from two pairs of triangles is made once.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    /// An edge (its point ids, ascending) crossing a triangle's plane.
    EdgePlane([u32; 2], TriId),
    /// Two edges in one plane.
    EdgeEdge([u32; 2], [u32; 2]),
}

/// Points have ids: each operand's points in turn, then the points the
/// arrangement makes.
struct Arrangement<'a> {
    operands: &'a [Operand<'a>],
    /// Each operand's first id; the last entry is the first made point's.
    offsets: Vec<u32>,
    created: Vec<Point>,
    /// Each made point's box (`Point::approx`), which decides most tests of
    /// it: computed once, because a point is tested in every triangle it
    /// lies in.
    boxes: Vec<(Vec3, f64)>,
    keys: HashMap<Key, u32>,
    works: Vec<BTreeMap<u32, Work>>,
    /// Union-find over ids: equal points share a root, the smallest id.
    /// After `merge_equal_points`, each id's entry is its root.
    parent: Vec<u32>,
    /// Per operand: edges (ids, ascending) that lie on other surfaces, with
    /// the triangles they lie on.
    curves: Vec<HashMap<[u32; 2], Vec<TriId>>>,
}

impl<'a> Arrangement<'a> {
    fn new(operands: &'a [Operand<'a>]) -> Self {
        let mut offsets = vec![0];
        for operand in operands {
            offsets.push(offsets.last().unwrap() + operand.mesh.points.len() as u32);
        }
        Self {
            operands,
            offsets,
            created: Vec::new(),
            boxes: Vec::new(),
            keys: HashMap::new(),
            works: operands.iter().map(|_| BTreeMap::new()).collect(),
            parent: Vec::new(),
            curves: operands.iter().map(|_| HashMap::new()).collect(),
        }
    }

    fn mesh(&self, m: usize) -> &'a Mesh {
        self.operands[m].mesh
    }

    /// The ids of a triangle's corners.
    fn corners(&self, m: usize, t: u32) -> [u32; 3] {
        self.mesh(m).triangles[t as usize].points.map(|v| self.offsets[m] + v)
    }

    /// The roots of a triangle's corners, once `merge_equal_points` ran.
    fn corner_roots(&self, m: usize, t: u32) -> [u32; 3] {
        self.corners(m, t).map(|id| self.parent[id as usize])
    }

    fn explicit_count(&self) -> u32 {
        *self.offsets.last().unwrap()
    }

    fn point(&self, id: u32) -> Point {
        if id < self.explicit_count() {
            let m = self.offsets.partition_point(|&o| o <= id) - 1;
            Point::Explicit(self.mesh(m).points[(id - self.offsets[m]) as usize])
        } else {
            self.created[(id - self.explicit_count()) as usize].clone()
        }
    }

    /// The box around point `id`.
    fn point_box(&self, id: u32) -> (Vec3, f64) {
        match id.checked_sub(self.explicit_count()) {
            Some(made) => self.boxes[made as usize],
            None => (self.point(id).to_vec3(), 0.0),
        }
    }

    fn create(&mut self, point: Point) -> u32 {
        self.boxes.push(point.approx());
        self.created.push(point);
        self.explicit_count() + self.created.len() as u32 - 1
    }

    /// Every pair of triangles of two operands that meet, as points and
    /// segments on both.
    /// Each triangle of the operand with fewer searches the other's tree
    /// for boxes that overlap its own and reach its plane: a long thin
    /// triangle at a slant has a box far larger than itself.
    fn find_contacts(&mut self) {
        for i in 0..self.operands.len() {
            for j in i + 1..self.operands.len() {
                let mut pairs = Vec::new();
                let count = |m: usize| self.operands[m].mesh.triangles.len();
                let (few, many) = if count(i) <= count(j) { (i, j) } else { (j, i) };
                let tree = &self.operands[many].index.tree;
                for s in 0..count(few) as u32 {
                    let [a, b, c] = self.mesh(few).corners(s);
                    let normal = (b - a).cross(c - a);
                    let meets = |bounds: &Aabb| bounds.meets_plane(a, normal);
                    tree.for_overlapping_where(&Aabb::around([a, b, c]), meets, |t| {
                        pairs.push(if few == i { (s, t) } else { (t, s) });
                    });
                }
                pairs.sort_unstable();
                for (s, t) in pairs {
                    self.contact([(i, s), (j, t)]);
                }
            }
        }
    }

    fn contact(&mut self, tris: [TriId; 2]) {
        let corners = tris.map(|(m, t)| self.mesh(m).corners(t));
        if !Aabb::around(corners[0]).overlaps(&Aabb::around(corners[1])) {
            return;
        }
        let Some(contact) = intersect(&corners[0], &corners[1]) else {
            return;
        };
        let [ca, cb] = &corners;
        // Ids, then the plane each segment's line lies on with the triangle's own.
        let (ids, lines, coplanar): (Vec<u32>, [Vec<[Vec3; 3]>; 2], bool) = match &contact {
            Contact::Crossing(ends) => {
                let ids: Vec<u32> = ends.iter().map(|&f| self.feature_id(f, tris, &corners)).collect();
                (ids, [vec![*cb], vec![*ca]], false)
            }
            Contact::Coplanar { axis, polygon } => {
                let ids = polygon.iter().map(|&(f, _)| self.feature_id(f, tris, &corners)).collect();
                let lines: Vec<[Vec3; 3]> = polygon.iter().map(|(_, line)| line.plane([ca, cb], *axis)).collect();
                (ids, [lines.clone(), lines], true)
            }
        };
        let n = ids.len();
        // A polygon is closed; a crossing or a two-point touch is one segment.
        let segments = if coplanar && n > 2 { n } else { n.saturating_sub(1) };
        for side in 0..2 {
            let (m, t) = tris[side];
            let work = self.works[m].entry(t).or_default();
            work.points.extend(&ids);
            for k in 0..segments {
                work.segments.push(Segment {
                    ends: [ids[k], ids[(k + 1) % n]],
                    source: tris[1 - side],
                    line: lines[side][k.min(lines[side].len() - 1)],
                });
            }
            if coplanar {
                work.coplanar.push(tris[1 - side]);
            }
        }
    }

    fn feature_id(&mut self, feature: Feature, tris: [TriId; 2], corners: &[[Vec3; 3]; 2]) -> u32 {
        let edge = |this: &Self, side: usize, edge: usize| {
            let c = this.corners(tris[side].0, tris[side].1);
            let [p, q] = [c[edge], c[(edge + 1) % 3]];
            [p.min(q), p.max(q)]
        };
        let key = match feature {
            Feature::Vertex { tri, vertex } => return self.corners(tris[tri].0, tris[tri].1)[vertex],
            Feature::EdgePlane { tri, edge: e } => Key::EdgePlane(edge(self, tri, e), tris[1 - tri]),
            Feature::EdgeEdge { edges: [ea, eb], .. } => Key::EdgeEdge(edge(self, 0, ea), edge(self, 1, eb)),
        };
        if let Some(&id) = self.keys.get(&key) {
            return id;
        }
        let id = self.create(feature.point([&corners[0], &corners[1]]));
        self.keys.insert(key, id);
        id
    }

    /// Where segments from two other operands cross inside a triangle: the
    /// point where its plane and both segments' planes meet.
    fn add_crossings(&mut self) {
        for m in 0..self.operands.len() {
            let tris: Vec<u32> = self.works[m].keys().copied().collect();
            for t in tris {
                let corners = self.mesh(m).corners(t);
                let work = &self.works[m][&t];
                if !work.segments.iter().any(|s| s.source.0 != work.segments[0].source.0) {
                    continue;
                }
                let axis = Triangulation::new(self.corners(m, t).map(|c| (c, self.point(c)))).axis();
                let mut found = Vec::new();
                for (i, s) in work.segments.iter().enumerate() {
                    for r in &work.segments[i + 1..] {
                        if s.source.0 != r.source.0 && self.cross(axis, s.ends, r.ends) {
                            found.push(Point::tpi([corners, s.line, r.line]).expect("crossing lines meet in a point"));
                        }
                    }
                }
                for point in found {
                    let id = self.create(point);
                    self.works[m].get_mut(&t).unwrap().points.push(id);
                }
            }
        }
        let total = self.explicit_count() as usize + self.created.len();
        self.parent = (0..total as u32).collect();
    }

    /// Whether two segments cross inside both, projected along `axis`.
    fn cross(&self, axis: usize, [a, b]: [u32; 2], [c, d]: [u32; 2]) -> bool {
        let [a, b, c, d] = [a, b, c, d].map(|id| self.point(id));
        let opposite = |x: Sign, y: Sign| x != Sign::Zero && y != Sign::Zero && x != y;
        opposite(orient2d_points(axis, [&a, &b, &c]), orient2d_points(axis, [&a, &b, &d]))
            && opposite(orient2d_points(axis, [&c, &d, &a]), orient2d_points(axis, [&c, &d, &b]))
    }

    fn find(&mut self, id: u32) -> u32 {
        let mut root = id;
        while self.parent[root as usize] != root {
            root = self.parent[root as usize];
        }
        let mut at = id;
        while self.parent[at as usize] != root {
            let next = self.parent[at as usize];
            self.parent[at as usize] = root;
            at = next;
        }
        root
    }

    fn union(&mut self, a: u32, b: u32) {
        let (a, b) = (self.find(a), self.find(b));
        self.parent[a.max(b) as usize] = a.min(b);
    }

    fn same(&self, a: u32, b: u32) -> bool {
        let (p, q) = (self.point(a), self.point(b));
        (0..3).all(|k| compare_on(k, &p, &q).is_eq())
    }

    /// Gives equal points one id: points made by different pairs, and
    /// points that fall on a corner of a triangle they lie in.
    fn merge_equal_points(&mut self) {
        let mut ids: Vec<u32> =
            self.works.iter().flat_map(|w| w.values().flat_map(|work| work.points.iter().copied())).collect();
        ids.sort_unstable();
        ids.dedup();
        let mut boxes: Vec<(Vec3, f64, u32)> = ids
            .iter()
            .map(|&id| {
                let (center, radius) = self.point_box(id);
                (center, radius, id)
            })
            .collect();
        boxes.sort_by(|a, b| a.0.x.total_cmp(&b.0.x).then(a.2.cmp(&b.2)));
        let widest = boxes.iter().map(|b| b.1).fold(0.0, f64::max);
        let near = |(a, r): (Vec3, f64), b: Vec3| (a - b).to_array().iter().all(|d| d.abs() <= r);
        for i in 0..boxes.len() {
            let (ci, ri, a) = boxes[i];
            for &(cj, rj, b) in &boxes[i + 1..] {
                if cj.x - ci.x > ri + widest {
                    break;
                }
                if near((ci, ri + rj), cj) && self.find(a) != self.find(b) && self.same(a, b) {
                    self.union(a, b);
                }
            }
        }

        for m in 0..self.operands.len() {
            let tris: Vec<u32> = self.works[m].keys().copied().collect();
            for t in tris {
                let corners = self.corners(m, t);
                let points = self.works[m][&t].points.clone();
                for p in points {
                    let root = self.find(p);
                    if corners.iter().any(|&c| self.find(c) == root) {
                        continue;
                    }
                    let around = self.point_box(root);
                    let mesh = self.mesh(m);
                    let corner = |c: u32| mesh.points[(c - self.offsets[m]) as usize];
                    if let Some(&c) = corners.iter().find(|&&c| near(around, corner(c)) && self.same(root, c)) {
                        self.union(root, c);
                    }
                }
            }
        }

        for id in 0..self.parent.len() as u32 {
            self.parent[id as usize] = self.find(id);
        }
        for m in 0..self.operands.len() {
            let tris: Vec<u32> = self.works[m].keys().copied().collect();
            for t in tris {
                let mut work = self.works[m].remove(&t).unwrap();
                let corners = self.corner_roots(m, t);
                work.points = work.points.iter().map(|&p| self.parent[p as usize]).collect();
                work.points.retain(|p| !corners.contains(p));
                work.points.sort_unstable();
                work.points.dedup();
                for segment in &mut work.segments {
                    segment.ends = segment.ends.map(|p| self.parent[p as usize]);
                }
                work.segments.retain(|s| s.ends[0] != s.ends[1]);
                work.coplanar.sort_unstable();
                work.coplanar.dedup();
                self.works[m].insert(t, work);
            }
        }
    }

    /// A point on an edge of a triangle also lies on the triangle across
    /// that edge: both must split there, or the result would not be closed.
    fn spread_border_points(&mut self) {
        for m in 0..self.operands.len() {
            let neighbours = &self.operands[m].index.neighbours;
            let mut spread: Vec<(u32, u32)> = Vec::new();
            for (&t, work) in &self.works[m] {
                if work.points.is_empty() {
                    continue;
                }
                let triangulation = Triangulation::new(self.corner_roots(m, t).map(|c| (c, self.point(c))));
                for &p in &work.points {
                    if let Some(e) = triangulation.border_edge(&self.point(p), self.point_box(p)) {
                        spread.push((neighbours[t as usize][e], p));
                    }
                }
            }
            for (t, p) in spread {
                let work = self.works[m].entry(t).or_default();
                if !work.points.contains(&p) {
                    work.points.push(p);
                    work.points.sort_unstable();
                }
            }
        }
    }

    /// Operand `m`'s surface: each triangle with work split by it, the
    /// others whole. Records the curves along the way.
    fn split(&mut self, m: usize, stop: &AtomicBool) -> Result<Parts, Error> {
        let mesh = self.mesh(m);
        let n = self.operands.len();
        let face_offset: u32 = self.operands[..m].iter().map(|o| o.mesh.faces.len() as u32).sum();
        let unknown = vec![Relation::Unknown; n];
        let mut split = vec![false; mesh.triangles.len()];
        let mut pieces = Vec::new();
        let mut curves: HashMap<[u32; 2], Vec<TriId>> = HashMap::new();
        for (&t, work) in &self.works[m] {
            if stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            split[t as usize] = true;
            let face = mesh.triangles[t as usize].face + face_offset;
            let corners = self.corner_roots(m, t);
            let mut triangulation = Triangulation::new(corners.map(|c| (c, self.point(c))));
            for &p in &work.points {
                triangulation.insert_point(p, self.point(p), self.point_box(p));
            }
            for segment in &work.segments {
                let [p, q] = segment.ends;
                triangulation.insert_segment(p, q, |u, v| {
                    curves.entry([u.min(v), u.max(v)]).or_default().push(segment.source);
                });
            }
            triangulation.improve();
            for ids in triangulation.triangles() {
                let mut relations = unknown.clone();
                for &(k, other) in &work.coplanar {
                    if relations[k] == Relation::Unknown {
                        relations[k] = self.coplanar_relation(&triangulation, ids, (k, other));
                    }
                }
                pieces.push(Piece {
                    ids,
                    face,
                    source: t,
                    relations,
                });
            }
        }
        for sources in curves.values_mut() {
            sources.sort_unstable();
            sources.dedup();
        }
        self.curves[m] = curves;
        let mut edges = HashMap::with_capacity(pieces.len() * 3);
        for (i, piece) in pieces.iter().enumerate() {
            let [a, b, c] = piece.ids;
            for edge in [(a, b), (b, c), (c, a)] {
                edges.insert(edge, i);
            }
        }
        Ok(Parts {
            whole: vec![Relation::Unknown; mesh.triangles.len() * n],
            split,
            pieces,
            edges,
            face_offset,
        })
    }

    /// `Same` or `Opposite` when the piece `ids` lies within `other`, a
    /// triangle in its plane; else `Unknown`.
    fn coplanar_relation(&self, triangulation: &Triangulation, ids: [u32; 3], (k, other): TriId) -> Relation {
        let axis = triangulation.axis();
        let c = self.corners(k, other).map(|c| self.point(c));
        let facing = orient2d_points(axis, [&c[0], &c[1], &c[2]]);
        let within = ids.iter().all(|&id| {
            let p = self.point(id);
            (0..3).all(|e| orient2d_points(axis, [&c[e], &c[(e + 1) % 3], &p]) * facing != Sign::Negative)
        });
        match (within, facing == triangulation.front()) {
            (false, _) => Relation::Unknown,
            (true, true) => Relation::Same,
            (true, false) => Relation::Opposite,
        }
    }

    /// Finds each part of operand `m` inside or outside every other
    /// operand `k`. Parts joined by edges that do not lie on `k`'s surface
    /// share their relation to it; each such group is decided by how a piece
    /// leaves `k`'s surface, else by casting a ray from a corner.
    fn label(&self, m: usize, parts: &mut Parts) -> Result<(), Error> {
        let n = self.operands.len();
        let neighbours = &self.operands[m].index.neighbours;
        let curves = &self.curves[m];
        let all: Vec<Part> = (0..neighbours.len() as u32)
            .filter(|&t| !parts.split[t as usize])
            .map(Part::Whole)
            .chain((0..parts.pieces.len()).map(Part::Piece))
            .collect();
        for k in (0..n).filter(|&k| k != m) {
            // The triangles of `k` an edge lies on.
            let on_k = |u: u32, v: u32| -> Vec<u32> {
                curves
                    .get(&[u.min(v), u.max(v)])
                    .map(|sources| sources.iter().filter(|s| s.0 == k).map(|s| s.1).collect())
                    .unwrap_or_default()
            };
            let whole_count = neighbours.len();
            let slot = |part: Part| match part {
                Part::Whole(t) => t as usize,
                Part::Piece(i) => whole_count + i,
            };
            let mut seen = vec![false; whole_count + parts.pieces.len()];
            for &start in &all {
                if parts.relation(start, k, n) != Relation::Unknown {
                    continue;
                }
                let mut group = vec![start];
                seen[slot(start)] = true;
                let mut next = 0;
                while let Some(&part) = group.get(next) {
                    next += 1;
                    let mut reach = |other: Part| {
                        if parts.relation(other, k, n) == Relation::Unknown && !std::mem::replace(&mut seen[slot(other)], true) {
                            group.push(other);
                        }
                    };
                    match part {
                        Part::Whole(t) => {
                            let corners = self.corner_roots(m, t);
                            for e in 0..3 {
                                let across = neighbours[t as usize][e];
                                if !parts.split[across as usize] {
                                    reach(Part::Whole(across));
                                } else if let Some(&i) = parts.edges.get(&(corners[(e + 1) % 3], corners[e])) {
                                    reach(Part::Piece(i));
                                }
                            }
                        }
                        Part::Piece(i) => {
                            let ids = parts.pieces[i].ids;
                            let source = parts.pieces[i].source;
                            for e in 0..3 {
                                let (u, v) = (ids[e], ids[(e + 1) % 3]);
                                if !on_k(u, v).is_empty() {
                                    continue;
                                }
                                if let Some(&j) = parts.edges.get(&(v, u)) {
                                    reach(Part::Piece(j));
                                    continue;
                                }
                                // An edge of the source triangle, with a whole triangle across.
                                let corners = self.corner_roots(m, source);
                                if let Some(f) = (0..3).find(|&f| (corners[f], corners[(f + 1) % 3]) == (u, v)) {
                                    reach(Part::Whole(neighbours[source as usize][f]));
                                }
                            }
                        }
                    }
                }
                let near = group.iter().find_map(|&part| {
                    let Part::Piece(i) = part else { return None };
                    let ids = parts.pieces[i].ids;
                    (0..3).find_map(|e| {
                        let sources = on_k(ids[e], ids[(e + 1) % 3]);
                        self.inside_near(k, ids[(e + 2) % 3], &sources)
                    })
                });
                let inside = match near {
                    Some(inside) => inside,
                    None => self.inside_by_ray(m, k, &group, parts).ok_or(Error::Unclassified)?,
                };
                let relation = if inside { Relation::Inside } else { Relation::Outside };
                for part in group {
                    parts.set_relation(part, k, n, relation);
                }
            }
        }
        Ok(())
    }

    /// Whether the side of an edge on `k`'s surface toward the point `w`
    /// lies inside `k`, from the triangles of `k` the edge lies on: one, or
    /// two that meet along it. `None` when that does not decide it.
    fn inside_near(&self, k: usize, w: u32, tris: &[u32]) -> Option<bool> {
        let mesh = self.mesh(k);
        let w = self.point(w);
        let below = |t: u32| {
            let [a, b, c] = mesh.corners(t).map(Point::Explicit);
            orient3d_points([&a, &b, &c, &w])
        };
        match *tris {
            [t] => match below(t) {
                Sign::Zero => None,
                s => Some(s == Sign::Negative),
            },
            [t1, t2] => {
                let (s1, s2) = (below(t1), below(t2));
                if s1 == Sign::Zero && s2 == Sign::Zero {
                    return None;
                }
                let first = mesh.triangles[t1 as usize].points;
                let tip = mesh.triangles[t2 as usize].points.into_iter().find(|v| !first.contains(v))?;
                let [a, b, c] = mesh.corners(t1);
                let (n1, n2) = (s1 == Sign::Negative, s2 == Sign::Negative);
                // A convex edge: inside is below both planes; a reflex or flat one, below either.
                Some(match orient3d(a, b, c, mesh.points[tip as usize]) {
                    Sign::Negative => n1 && n2,
                    _ => n1 || n2,
                })
            }
            _ => None,
        }
    }

    /// Casts a ray at `k` from an input point of operand `m` in the group,
    /// one that does not lie on `k`'s surface.
    fn inside_by_ray(&self, m: usize, k: usize, group: &[Part], parts: &Parts) -> Option<bool> {
        let (mesh, other) = (self.mesh(m), self.operands[k]);
        let first = self.offsets[m];
        group
            .iter()
            .flat_map(|&part| match part {
                Part::Whole(t) => mesh.triangles[t as usize].points.map(|p| first + p),
                Part::Piece(i) => parts.pieces[i].ids,
            })
            .filter(|&id| first <= id && id < self.offsets[m + 1])
            .find_map(|id| contains(other.mesh, &other.index.tree, mesh.points[(id - first) as usize]))
    }

    /// The result's mesh from the kept triangles: points numbered in the
    /// order they are first used, made points rounded once.
    fn assemble(&self, kept: Vec<([u32; 3], u32)>, csg: &Csg) -> Mesh {
        let mut index = vec![u32::MAX; self.parent.len()];
        let mut points = Vec::new();
        let mut triangles: Vec<Triangle> = kept
            .into_iter()
            .map(|(ids, face)| Triangle {
                points: ids.map(|id| {
                    let slot = &mut index[id as usize];
                    if *slot == u32::MAX {
                        points.push(self.point(id).to_vec3());
                        *slot = points.len() as u32 - 1;
                    }
                    *slot
                }),
                face,
            })
            .collect();
        let faces = (self.operands.iter().enumerate())
            .flat_map(|(m, o)| {
                let subtracted = csg.subtracted(m);
                o.mesh.faces.iter().map(move |&face| Face {
                    reversed: face.reversed != subtracted,
                    ..face
                })
            })
            .collect();
        untip(&points, &mut triangles, rounding_unit(&points, f64::EPSILON));
        Mesh::new(points, triangles, faces)
    }
}

//! Where two triangles meet, decided exactly. Every point is named by the
//! features it comes from (a vertex, an edge crossing a plane, two edges
//! crossing), and built as an exact [`Point`], never rounded.
//!
//! Triangles must not be degenerate (three distinct points, not collinear).
//! Edge `i` of a triangle runs from vertex `i` to vertex `i + 1`.

use crate::math::Vec3;
use crate::math::predicates::{Point, Sign, compare_on, orient2d_points, orient3d};

/// A point where two triangles meet. `tri` is 0 for the first triangle, 1
/// for the second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    /// A vertex of one triangle.
    Vertex { tri: usize, vertex: usize },
    /// Where an edge of one triangle crosses the other's plane, inside the edge.
    EdgePlane { tri: usize, edge: usize },
    /// Where the lines of an edge of the first and an edge of the second
    /// cross; the triangles lie in one plane, projected along `axis`.
    EdgeEdge { edges: [usize; 2], axis: usize },
}

impl Feature {
    pub fn point(&self, tris: [&[Vec3; 3]; 2]) -> Point {
        match *self {
            Feature::Vertex { tri, vertex } => Point::Explicit(tris[tri][vertex]),
            Feature::EdgePlane { tri, edge } => {
                Point::lpi(edge_points(tris[tri], edge), *tris[1 - tri])
                    .expect("an edge that crosses a plane is not parallel to it")
            }
            Feature::EdgeEdge {
                edges: [ea, eb],
                axis,
            } => {
                let plane = Line { tri: 1, edge: eb }.plane(tris, axis);
                Point::lpi(edge_points(tris[0], ea), plane).expect("crossing edges are not parallel")
            }
        }
    }
}

/// How two triangles meet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Contact {
    /// Their planes cross, and they share the segment between the two
    /// points, in the direction of `n1 × n2` (their normals); one point when
    /// both are the same.
    Crossing([Feature; 2]),
    /// They lie in one plane and share a convex polygon, counter-clockwise
    /// seen from the front of the first; a segment or a point when they only
    /// touch. Each corner comes with the edge line its side to the next
    /// corner lies on; `axis` is one the plane is not parallel to.
    Coplanar { axis: usize, polygon: Vec<(Feature, Line)> },
}

/// Where triangles `a` and `b` meet, if they do.
pub fn intersect(a: &[Vec3; 3], b: &[Vec3; 3]) -> Option<Contact> {
    let side_a = a.map(|p| orient3d(b[0], b[1], b[2], p));
    let side_b = b.map(|p| orient3d(a[0], a[1], a[2], p));
    if one_side(side_a) || one_side(side_b) {
        return None;
    }
    if side_a == [Sign::Zero; 3] {
        return coplanar(a, b);
    }
    let span_a = Span::new(side_a);
    let span_b = Span::new(side_b);
    // Along d = n_a × n_b: whether a point of `b` lies after one of `a`.
    let after = |x: End, y: End| {
        let [p, q] = [a[x.from], a[x.to]];
        let [r, s] = [b[y.from], b[y.to]];
        orient3d(p, q, r, s) * x.direction(&side_a) * y.direction(&side_b)
    };
    let (a_first, a_last) = span_a.ordered(Sign::Negative);
    let (b_first, b_last) = span_b.ordered(Sign::Positive);
    let start = match after(a_first, b_first) {
        Sign::Negative => (0, a_first),
        Sign::Zero => preferred(a_first, &side_a, b_first, &side_b),
        Sign::Positive => (1, b_first),
    };
    let end = match after(a_last, b_last) {
        Sign::Negative => (1, b_last),
        Sign::Zero => preferred(a_last, &side_a, b_last, &side_b),
        Sign::Positive => (0, a_last),
    };
    // The overlap is empty when it starts after it ends, which only a start
    // and an end from different triangles can do.
    let order = match (start.0, end.0) {
        (0, 1) => after(start.1, end.1),
        (1, 0) => -after(end.1, start.1),
        _ => Sign::Positive,
    };
    if order == Sign::Negative {
        return None;
    }
    let sides = [&side_a, &side_b];
    Some(Contact::Crossing([start, end].map(|(tri, end)| end.feature(tri, sides[tri]))))
}

/// All three on one side, none on the plane.
fn one_side(sides: [Sign; 3]) -> bool {
    sides[0] != Sign::Zero && sides[1] == sides[0] && sides[2] == sides[0]
}

/// A point of one triangle on the other's plane, on the line through the
/// directed edge `from` to `to`, at least one of them off the plane.
#[derive(Clone, Copy, Debug)]
struct End {
    from: usize,
    to: usize,
}

impl End {
    /// The side of the plane that the edge runs toward.
    fn direction(self, sides: &[Sign; 3]) -> Sign {
        match sides[self.to] {
            Sign::Zero => -sides[self.from],
            to => to,
        }
    }

    fn feature(self, tri: usize, sides: &[Sign; 3]) -> Feature {
        if sides[self.to] == Sign::Zero {
            Feature::Vertex { tri, vertex: self.to }
        } else if sides[self.from] == Sign::Zero {
            Feature::Vertex { tri, vertex: self.from }
        } else {
            Feature::EdgePlane { tri, edge: edge_between(self.from, self.to) }
        }
    }
}

/// The segment where a triangle meets the other's plane.
struct Span {
    /// The vertex alone on its side, the others across the plane or on it;
    /// `None` when the triangle only touches the plane at one vertex.
    lone: Option<usize>,
    ends: [End; 2],
    lone_side: Sign,
}

impl Span {
    /// `sides` are neither all on one side nor all on the plane.
    fn new(sides: [Sign; 3]) -> Self {
        let lone = (0..3).find(|&i| {
            let s = sides[i];
            s != Sign::Zero && (1..3).all(|k| sides[(i + k) % 3] != s)
        });
        match lone {
            Some(i) => Self {
                lone,
                ends: [1, 2].map(|k| End { from: i, to: (i + k) % 3 }),
                lone_side: sides[i],
            },
            None => {
                let z = (0..3).find(|&i| sides[i] == Sign::Zero).unwrap();
                let end = End { from: z, to: (z + 1) % 3 };
                Self {
                    lone,
                    ends: [end, end],
                    lone_side: Sign::Zero,
                }
            }
        }
    }

    /// Its ends in the direction of `n_a × n_b`. The end toward vertex
    /// `lone + 2` comes second when the lone vertex lies on the side
    /// `second_after` of the other plane (negative for the first triangle,
    /// positive for the second).
    fn ordered(&self, second_after: Sign) -> (End, End) {
        let [first, second] = self.ends;
        match self.lone {
            Some(_) if self.lone_side == second_after => (first, second),
            Some(_) => (second, first),
            None => (first, first),
        }
    }
}

/// Of two ends at the same point, a vertex if either is one, else the first triangle's.
fn preferred(a: End, side_a: &[Sign; 3], b: End, side_b: &[Sign; 3]) -> (usize, End) {
    let is_vertex = |e: End, sides: &[Sign; 3]| sides[e.from] == Sign::Zero || sides[e.to] == Sign::Zero;
    if !is_vertex(a, side_a) && is_vertex(b, side_b) {
        (1, b)
    } else {
        (0, a)
    }
}

/// Two triangles in one plane: the second clipped by the first's edges
/// (Sutherland-Hodgman), projected along an axis the plane is not parallel to.
fn coplanar(a: &[Vec3; 3], b: &[Vec3; 3]) -> Option<Contact> {
    let normal = (a[1] - a[0]).cross(a[2] - a[0]).to_array();
    let mut axes = [0, 1, 2];
    axes.sort_by(|&i, &j| normal[j].abs().total_cmp(&normal[i].abs()));
    let points_a = a.map(Point::Explicit);
    let points_b = b.map(Point::Explicit);
    let orient = |axis, t: &[Point; 3]| orient2d_points(axis, [&t[0], &t[1], &t[2]]);
    let (axis, front) = axes
        .into_iter()
        .map(|axis| (axis, orient(axis, &points_a)))
        .find(|(_, s)| *s != Sign::Zero)
        .expect("a triangle that is not degenerate");

    // The polygon, counter-clockwise like `a`; each vertex with the line its
    // outgoing edge lies on.
    let mut order = [0, 1, 2];
    if orient(axis, &points_b) != front {
        order.reverse();
    }
    let mut polygon: Vec<Corner> = (0..3)
        .map(|k| {
            let (v, next) = (order[k], order[(k + 1) % 3]);
            Corner {
                feature: Feature::Vertex { tri: 1, vertex: v },
                point: points_b[v].clone(),
                line: Line { tri: 1, edge: edge_between(v, next) },
            }
        })
        .collect();

    for edge in 0..3 {
        let [p, q] = [&points_a[edge], &points_a[(edge + 1) % 3]];
        let inside = |c: &Corner| orient2d_points(axis, [p, q, &c.point]) * front;
        let clip = Line { tri: 0, edge };
        let sides: Vec<Sign> = polygon.iter().map(inside).collect();
        let mut clipped = Vec::with_capacity(polygon.len() + 1);
        for k in 0..polygon.len() {
            let next = (k + 1) % polygon.len();
            let corner = &polygon[k];
            let (here, there) = (sides[k], sides[next]);
            if here != Sign::Negative {
                // Leaving the polygon's edge for the clip line when it runs outside.
                let line = if here == Sign::Zero && there == Sign::Negative { clip } else { corner.line };
                clipped.push(Corner { line, ..corner.clone() });
            }
            if here != Sign::Zero && there != Sign::Zero && here != there {
                let feature = corner.line.crossing(clip, axis);
                let point = feature.point([a, b]);
                let line = if here == Sign::Positive { clip } else { corner.line };
                clipped.push(Corner { feature, point, line });
            }
        }
        polygon = clipped;
        if polygon.is_empty() {
            return None;
        }
    }

    // Touching contacts leave repeated points; the last of a run leaves it.
    let [i, j] = [(axis + 1) % 3, (axis + 2) % 3];
    let same = |x: &Point, y: &Point| compare_on(i, x, y).is_eq() && compare_on(j, x, y).is_eq();
    let mut corners: Vec<Corner> = Vec::with_capacity(polygon.len());
    for corner in polygon {
        match corners.last_mut() {
            Some(last) if same(&last.point, &corner.point) => last.line = corner.line,
            _ => corners.push(corner),
        }
    }
    while corners.len() > 1 && same(&corners[0].point, &corners.last().unwrap().point) {
        corners.pop();
    }
    let polygon = corners.into_iter().map(|c| (c.feature, c.line)).collect();
    Some(Contact::Coplanar { axis, polygon })
}

#[derive(Clone)]
struct Corner {
    feature: Feature,
    point: Point,
    /// The line the edge to the next corner lies on.
    line: Line,
}

/// The line through an edge of one of the two triangles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub tri: usize,
    pub edge: usize,
}

impl Line {
    /// A plane through the line along `axis`: it meets the triangles' common
    /// plane, which `axis` is not parallel to, in exactly this line.
    pub fn plane(self, tris: [&[Vec3; 3]; 2], axis: usize) -> [Vec3; 3] {
        let [p, q] = edge_points(tris[self.tri], self.edge);
        let mut above = p.to_array();
        above[axis] += if above[axis] == 0.0 { 1.0 } else { above[axis].abs() };
        [p, q, Vec3::from(above)]
    }

    /// Where this line meets `clip`, an edge line of the first triangle.
    fn crossing(self, clip: Line, axis: usize) -> Feature {
        if self.tri == 0 {
            // Two edge lines of the first triangle meet at its shared vertex.
            let vertex = if self.edge == (clip.edge + 1) % 3 { self.edge } else { clip.edge };
            Feature::Vertex { tri: 0, vertex }
        } else {
            Feature::EdgeEdge {
                edges: [clip.edge, self.edge],
                axis,
            }
        }
    }
}

/// The edge joining two different vertices.
fn edge_between(i: usize, j: usize) -> usize {
    if j == (i + 1) % 3 { i } else { j }
}

fn edge_points(tri: &[Vec3; 3], edge: usize) -> [Vec3; 2] {
    [tri[edge], tri[(edge + 1) % 3]]
}

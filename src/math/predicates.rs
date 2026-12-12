//! Exact geometric predicates: every decision is the sign of the exact value,
//! never of a rounded one. Explicit points (f64 coordinates) go through
//! Shewchuk's error bounds and then expansions; implicit points (exact
//! intersections that are never rounded, after Attene, "Indirect Predicates
//! for Geometric Constructions", 2020) through intervals, then expansions.

use std::cmp::Ordering;
use std::ops::{Mul, Neg};

use super::Vec3;
use super::expansion::Expansion;
use super::interval::Interval;

/// Unit roundoff of f64 (Shewchuk's epsilon).
const EPS: f64 = f64::EPSILON / 2.0;
const ORIENT2D_BOUND: f64 = (3.0 + 16.0 * EPS) * EPS;
const ORIENT3D_BOUND: f64 = (7.0 + 56.0 * EPS) * EPS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    Negative,
    Zero,
    Positive,
}

impl Sign {
    pub fn of(x: f64) -> Self {
        if x > 0.0 {
            Self::Positive
        } else if x < 0.0 {
            Self::Negative
        } else {
            Self::Zero
        }
    }

    pub fn ordering(self) -> Ordering {
        match self {
            Self::Negative => Ordering::Less,
            Self::Zero => Ordering::Equal,
            Self::Positive => Ordering::Greater,
        }
    }

    /// `Negative` for an odd `n`.
    fn parity(n: usize) -> Self {
        if n % 2 == 0 { Self::Positive } else { Self::Negative }
    }
}

impl Neg for Sign {
    type Output = Self;
    fn neg(self) -> Self {
        match self {
            Self::Negative => Self::Positive,
            Self::Zero => Self::Zero,
            Self::Positive => Self::Negative,
        }
    }
}

impl Mul for Sign {
    type Output = Self;
    fn mul(self, other: Self) -> Self {
        match other {
            Self::Negative => -self,
            Self::Zero => Self::Zero,
            Self::Positive => self,
        }
    }
}

/// Arithmetic that a predicate's formula is evaluated in: intervals to
/// filter, expansions to decide exactly.
pub trait Number: Sized + Clone {
    fn from_f64(x: f64) -> Self;
    fn plus(&self, other: &Self) -> Self;
    fn minus(&self, other: &Self) -> Self;
    fn times(&self, other: &Self) -> Self;
}

/// The sign of a formula: from its interval when that excludes zero, else
/// from its exact value.
fn filtered(fast: Interval, exact: impl FnOnce() -> Expansion) -> Sign {
    fast.sign().unwrap_or_else(|| exact().sign())
}

/// Positive when `c` lies left of the line from `a` to `b`.
fn orient2d(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> Sign {
    let left = (b[0] - a[0]) * (c[1] - a[1]);
    let right = (b[1] - a[1]) * (c[0] - a[0]);
    let det = left - right;
    // Same signs of the two products are the only case that can cancel.
    let magnitude = if left > 0.0 && right > 0.0 {
        left + right
    } else if left < 0.0 && right < 0.0 {
        -left - right
    } else {
        return Sign::of(det);
    };
    if det.abs() >= ORIENT2D_BOUND * magnitude {
        return Sign::of(det);
    }
    let rows = [b, c].map(|p| [0, 1].map(|i| diff::<Expansion>(p[i], a[i])));
    det2(&rows).sign()
}

/// `orient2d_points` from the points' boxes (`Point::approx`), projected
/// along `drop`; `None` when the boxes are too close to the line to tell.
/// Callers that test the same points many times keep their boxes.
pub fn orient2d_approx(drop: usize, boxes: [(Vec3, f64); 3]) -> Option<Sign> {
    let axes = [(drop + 1) % 3, (drop + 2) % 3];
    let [(a, ra), (b, rb), (c, rc)] = boxes.map(|(p, r)| (axes.map(|k| p.to_array()[k]), r));
    let u = [b[0] - a[0], b[1] - a[1]];
    let v = [c[0] - a[0], c[1] - a[1]];
    let (left, right) = (u[0] * v[1], u[1] * v[0]);
    let det = left - right;
    let (nu, nv) = (u[0].abs() + u[1].abs(), v[0].abs() + v[1].abs());
    // How far each difference may be off: the boxes, then its rounding.
    let (eu, ev) = (ra + rb + EPS * nu, ra + rc + EPS * nv);
    let bound = eu * nv + ev * nu + 2.0 * eu * ev + 3.0 * EPS * (left.abs() + right.abs());
    (det.abs() > (1.0 + 8.0 * EPS) * bound).then(|| Sign::of(det))
}

/// Positive when `d` lies on the side of the plane through `a`, `b`, `c`
/// that `(b - a) × (c - a)` points to: where the three appear counter-clockwise.
pub fn orient3d(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> Sign {
    let [u, v, w] = [b - a, c - a, d - a];
    let minors = [
        (v.y * w.z, v.z * w.y),
        (v.z * w.x, v.x * w.z),
        (v.x * w.y, v.y * w.x),
    ];
    let det = u.x * (minors[0].0 - minors[0].1)
        + u.y * (minors[1].0 - minors[1].1)
        + u.z * (minors[2].0 - minors[2].1);
    let permanent = u.x.abs() * (minors[0].0.abs() + minors[0].1.abs())
        + u.y.abs() * (minors[1].0.abs() + minors[1].1.abs())
        + u.z.abs() * (minors[2].0.abs() + minors[2].1.abs());
    if det.abs() > ORIENT3D_BOUND * permanent {
        return Sign::of(det);
    }
    let rows = [b, c, d].map(|p| sub(&lift::<Expansion>(p), &lift(a)));
    det3(&rows).sign()
}

/// A point given by f64 coordinates, or an intersection of lines and planes
/// through such points, kept exact.
#[derive(Clone, Debug)]
pub enum Point {
    Explicit(Vec3),
    /// Where a line crosses a plane.
    Lpi(Lpi),
    /// Where three planes meet.
    Tpi(Tpi),
}

#[derive(Clone, Debug)]
pub struct Lpi {
    line: [Vec3; 2],
    plane: [Vec3; 3],
    /// The sign of the denominator.
    w: Sign,
}

#[derive(Clone, Debug)]
pub struct Tpi {
    planes: [[Vec3; 3]; 3],
    /// The sign of the denominator.
    w: Sign,
}

impl Point {
    /// Where the line through `line` crosses the plane through `plane`.
    /// `None` when they are parallel or the plane's points are collinear.
    pub fn lpi(line: [Vec3; 2], plane: [Vec3; 3]) -> Option<Self> {
        let w = filtered(lpi_terms::<Interval>(line, plane).0, || {
            lpi_terms::<Expansion>(line, plane).0
        });
        (w != Sign::Zero).then_some(Self::Lpi(Lpi { line, plane, w }))
    }

    /// Where the planes through each of `planes` meet. `None` unless they
    /// meet in exactly one point.
    pub fn tpi(planes: [[Vec3; 3]; 3]) -> Option<Self> {
        let w = filtered(tpi_terms::<Interval>(&planes).0, || {
            tpi_terms::<Expansion>(&planes).0
        });
        (w != Sign::Zero).then_some(Self::Tpi(Tpi { planes, w }))
    }

    /// The point rounded to f64, within a few ulps.
    pub fn to_vec3(&self) -> Vec3 {
        if let Self::Explicit(p) = self {
            return *p;
        }
        let origin = self.anchor();
        let (x, w) = self.homogeneous::<Expansion>(origin);
        let w = w.estimate();
        origin + Vec3::from(x.map(|c| c.estimate() / w))
    }

    /// A box around the point: its centre and the largest distance on any
    /// axis from there to the point. Cheap, from intervals, to sort and group
    /// points before exact comparisons.
    pub fn approx(&self) -> (Vec3, f64) {
        let origin = match self {
            Self::Explicit(p) => return (*p, 0.0),
            _ => self.anchor(),
        };
        let (x, w) = self.homogeneous::<Interval>(origin);
        if w.sign().is_none() {
            let p = self.to_vec3();
            return (p, 1e-12 * (1.0 + p.x.abs().max(p.y.abs()).max(p.z.abs())));
        }
        let (wl, wh) = w.bounds();
        let mut center = [0.0; 3];
        let mut radius: f64 = 0.0;
        for k in 0..3 {
            let (xl, xh) = x[k].bounds();
            let quotients = [xl / wl, xl / wh, xh / wl, xh / wh];
            let lo = quotients.into_iter().fold(f64::INFINITY, f64::min).next_down();
            let hi = quotients.into_iter().fold(f64::NEG_INFINITY, f64::max).next_up();
            let mid = (lo + hi) / 2.0;
            let c = origin.to_array()[k] + mid;
            center[k] = c;
            // Half the width, and the roundings of the centre.
            radius = radius.max((hi - lo) / 2.0 + 4.0 * EPS * (c.abs() + mid.abs() + (hi - lo)));
        }
        (Vec3::from(center), radius)
    }

    fn explicit(&self) -> Option<Vec3> {
        match self {
            Self::Explicit(p) => Some(*p),
            _ => None,
        }
    }

    /// One of the explicit points it is built from, as a nearby origin.
    fn anchor(&self) -> Vec3 {
        match self {
            Self::Explicit(p) => *p,
            Self::Lpi(lpi) => lpi.line[0],
            Self::Tpi(tpi) => tpi.planes[0][0],
        }
    }

    fn w_sign(&self) -> Sign {
        match self {
            Self::Explicit(_) => Sign::Positive,
            Self::Lpi(lpi) => lpi.w,
            Self::Tpi(tpi) => tpi.w,
        }
    }

    /// Homogeneous coordinates relative to `origin`: the point is
    /// `origin + x / w`.
    fn homogeneous<T: Number>(&self, origin: Vec3) -> ([T; 3], T) {
        match self {
            Self::Explicit(p) => (sub(&lift(*p), &lift(origin)), T::from_f64(1.0)),
            Self::Lpi(lpi) => {
                let [p, q] = lpi.line;
                let (w, num) = lpi_terms::<T>(lpi.line, lpi.plane);
                let pq = sub(&lift(q), &lift(p));
                let to_p = sub(&lift(p), &lift(origin));
                (add(&scale(&to_p, &w), &scale(&pq, &num)), w)
            }
            Self::Tpi(tpi) => {
                let (w, x) = tpi_terms::<T>(&tpi.planes);
                let to_a = sub(&lift(tpi.planes[0][0]), &lift(origin));
                (add(&scale(&to_a, &w), &x), w)
            }
        }
    }
}

/// The denominator `n · (q - p)` and numerator `n · (r - p)` of the line
/// parameter where the line `p q` meets the plane `r s t` with normal `n`.
fn lpi_terms<T: Number>([p, q]: [Vec3; 2], [r, s, t]: [Vec3; 3]) -> (T, T) {
    let n = cross(&sub(&lift(s), &lift(r)), &sub(&lift(t), &lift(r)));
    let pq = sub(&lift(q), &lift(p));
    let pr = sub(&lift(r), &lift(p));
    (dot(&n, &pq), dot(&n, &pr))
}

/// The denominator and numerator of the three planes' meeting point,
/// relative to the first plane's first point `o`: with each plane's normal
/// `n_i` and offset `d_i = n_i · (a_i - o)`, the point is
/// `o + (d1 n2×n3 + d2 n3×n1 + d3 n1×n2) / (n1 · n2×n3)`.
fn tpi_terms<T: Number>(planes: &[[Vec3; 3]; 3]) -> (T, [T; 3]) {
    let o = lift::<T>(planes[0][0]);
    let [n1, n2, n3] = planes.map(|[a, b, c]| cross(&sub(&lift(b), &lift(a)), &sub(&lift(c), &lift(a))));
    let [d1, d2, d3] = [(&n1, 0), (&n2, 1), (&n3, 2)].map(|(n, i)| dot(n, &sub(&lift(planes[i][0]), &o)));
    let [c23, c31, c12] = [cross(&n2, &n3), cross(&n3, &n1), cross(&n1, &n2)];
    let w = dot(&n1, &c23);
    let x = add(&add(&scale(&c23, &d1), &scale(&c31, &d2)), &scale(&c12, &d3));
    (w, x)
}

/// [`orient3d`] for any points.
pub fn orient3d_points(points: [&Point; 4]) -> Sign {
    if let [Some(a), Some(b), Some(c), Some(d)] = points.map(Point::explicit) {
        return orient3d(a, b, c, d);
    }
    if coplanar_by_construction(&points) {
        return Sign::Zero;
    }
    let w = w_signs(&points);
    match points.iter().position(|p| p.explicit().is_some()) {
        // The determinant of the rows (x, w), expanded along the explicit
        // point's row (0, 0, 0, 1).
        Some(e) => {
            let origin = points[e].anchor();
            let others = without(&points, e);
            let det = filtered(rows_xyz::<Interval>(&others, origin), || {
                rows_xyz::<Expansion>(&others, origin)
            });
            Sign::parity(e) * det * w
        }
        // Rows (x, w) relative to `o`: orient3d is minus their determinant.
        None => {
            let origin = points[0].anchor();
            let det = filtered(rows_xyzw::<Interval>(&points, origin), || {
                rows_xyzw::<Expansion>(&points, origin)
            });
            -det * w
        }
    }
}

/// [`orient2d`] for any points, projected along axis `drop` (0 for X, 1 for
/// Y, 2 for Z): positive when the three run counter-clockwise seen from that
/// axis's positive side.
pub fn orient2d_points(drop: usize, points: [&Point; 3]) -> Sign {
    let axes = [(drop + 1) % 3, (drop + 2) % 3];
    if let [Some(a), Some(b), Some(c)] = points.map(Point::explicit) {
        let [a, b, c] = [a, b, c].map(|p| axes.map(|k| p.to_array()[k]));
        return orient2d(a, b, c);
    }
    if collinear_by_construction(&points) || on_two_planes_by_construction(&points) {
        return Sign::Zero;
    }
    let w = w_signs(&points);
    match points.iter().position(|p| p.explicit().is_some()) {
        // The determinant of the rows (x_i, x_j, w), expanded along the
        // explicit point's row (0, 0, 1).
        Some(e) => {
            let origin = points[e].anchor();
            let others = without(&points, e);
            let det = filtered(rows_projected::<Interval>(&others, origin, axes), || {
                rows_projected::<Expansion>(&others, origin, axes)
            });
            Sign::parity(e) * det * w
        }
        None => {
            let origin = points[0].anchor();
            let det = filtered(rows_projected_w::<Interval>(&points, origin, axes), || {
                rows_projected_w::<Expansion>(&points, origin, axes)
            });
            det * w
        }
    }
}

/// Orders two points by their coordinate along `axis`.
pub fn compare_on(axis: usize, a: &Point, b: &Point) -> Ordering {
    if let (Some(a), Some(b)) = (a.explicit(), b.explicit()) {
        return a.to_array()[axis].total_cmp(&b.to_array()[axis]);
    }
    let origin = b.explicit().unwrap_or_else(|| a.anchor());
    let sign = filtered(difference::<Interval>(axis, a, b, origin), || {
        difference::<Expansion>(axis, a, b, origin)
    });
    (sign * a.w_sign() * b.w_sign()).ordering()
}

/// `x_a w_b - x_b w_a` along `axis`: it has the sign of `x_a / w_a - x_b / w_b`
/// times that of `w_a w_b`.
fn difference<T: Number>(axis: usize, a: &Point, b: &Point, origin: Vec3) -> T {
    let (xa, wa) = a.homogeneous::<T>(origin);
    let (xb, wb) = b.homogeneous::<T>(origin);
    xa[axis].times(&wb).minus(&xb[axis].times(&wa))
}

/// Whether the points lie on one line because of how they are made: each
/// is a point of a line, or that line crossing a plane. Points on edges are
/// common, and deciding them by arithmetic needs the slow exact path.
fn collinear_by_construction(points: &[&Point]) -> bool {
    let on = |line: &[Vec3; 2], p: &Point| match p {
        Point::Explicit(x) => line.contains(x),
        Point::Lpi(lpi) => lpi.line == *line || lpi.line == [line[1], line[0]],
        Point::Tpi(_) => false,
    };
    points.iter().any(|p| match p {
        Point::Lpi(lpi) => points.iter().all(|q| on(&lpi.line, q)),
        _ => false,
    })
}

/// Whether three lines crossing planes do so on one line because two
/// planes hold every point: each holds one point's line or plane and the
/// other its plane or line, and is spanned by at most four explicit points.
/// The planes differ, since no line lies in the plane it crosses, so the
/// points are on the line where they meet. Edges of a planar quad crossing
/// a face are common, and only the slow exact path finds them zero.
fn on_two_planes_by_construction(points: &[&Point; 3]) -> bool {
    let [Point::Lpi(a), Point::Lpi(b), Point::Lpi(c)] = *points else {
        return false;
    };
    let lpis = [a, b, c];
    let in_one_plane = |groups: [&[Vec3]; 3]| {
        let mut spanning = [Vec3::ZERO; 4];
        let mut count = 0;
        for &x in groups.iter().copied().flatten() {
            if !spanning[..count].contains(&x) {
                if count == 4 {
                    return false;
                }
                spanning[count] = x;
                count += 1;
            }
        }
        let [p, q, r, s] = spanning;
        count < 4 || orient3d(p, q, r, s) == Sign::Zero
    };
    // Which points give their line to the first plane; the swap is the same split.
    (0..4).any(|lines_first: usize| {
        let first = |k: usize| lines_first >> k & 1 == 1;
        let group = |k: usize, line: bool| -> &[Vec3] {
            if line { &lpis[k].line } else { &lpis[k].plane }
        };
        in_one_plane([0, 1, 2].map(|k| group(k, first(k))))
            && in_one_plane([0, 1, 2].map(|k| group(k, !first(k))))
    })
}

/// Whether the points lie in one plane because of how they are made: three
/// of them on a line, or three explicit ones through which the fourth is
/// made (a line crossing their plane, planes meeting in it).
fn coplanar_by_construction(points: &[&Point; 4]) -> bool {
    let same = |plane: &[Vec3; 3], others: &[Vec3]| others.iter().all(|x| plane.contains(x));
    (0..4).any(|skip| {
        let others = without(points, skip);
        if collinear_by_construction(&others) {
            return true;
        }
        let Some(explicit) = others.iter().map(|p| p.explicit()).collect::<Option<Vec<Vec3>>>() else {
            return false;
        };
        match points[skip] {
            Point::Explicit(_) => false,
            Point::Lpi(lpi) => same(&lpi.plane, &explicit),
            Point::Tpi(tpi) => tpi.planes.iter().any(|plane| same(plane, &explicit)),
        }
    })
}

fn w_signs(points: &[&Point]) -> Sign {
    points.iter().fold(Sign::Positive, |s, p| s * p.w_sign())
}

/// The points other than the one at `skip`, in order.
fn without<'a, const N: usize>(points: &[&'a Point; N], skip: usize) -> Vec<&'a Point> {
    (0..N).filter(|&k| k != skip).map(|k| points[k]).collect()
}

/// The determinant of the three points' rows `x`.
fn rows_xyz<T: Number>(points: &[&Point], origin: Vec3) -> T {
    let rows = [0, 1, 2].map(|k| points[k].homogeneous::<T>(origin).0);
    det3(&rows)
}

/// The determinant of the four points' rows `(x, w)`.
fn rows_xyzw<T: Number>(points: &[&Point; 4], origin: Vec3) -> T {
    let rows = points.map(|p| {
        let ([x, y, z], w) = p.homogeneous::<T>(origin);
        [x, y, z, w]
    });
    det4(&rows)
}

/// The determinant of the two points' rows `x` along `axes`.
fn rows_projected<T: Number>(points: &[&Point], origin: Vec3, axes: [usize; 2]) -> T {
    let rows = [0, 1].map(|k| {
        let (x, _) = points[k].homogeneous::<T>(origin);
        axes.map(|a| x[a].clone())
    });
    det2(&rows)
}

/// The determinant of the three points' rows `(x, w)` along `axes`.
fn rows_projected_w<T: Number>(points: &[&Point; 3], origin: Vec3, axes: [usize; 2]) -> T {
    let rows = points.map(|p| {
        let (x, w) = p.homogeneous::<T>(origin);
        [x[axes[0]].clone(), x[axes[1]].clone(), w]
    });
    det3(&rows)
}

fn diff<T: Number>(a: f64, b: f64) -> T {
    T::from_f64(a).minus(&T::from_f64(b))
}

fn lift<T: Number>(p: Vec3) -> [T; 3] {
    p.to_array().map(T::from_f64)
}

fn sub<T: Number>(a: &[T; 3], b: &[T; 3]) -> [T; 3] {
    [0, 1, 2].map(|i| a[i].minus(&b[i]))
}

fn add<T: Number>(a: &[T; 3], b: &[T; 3]) -> [T; 3] {
    [0, 1, 2].map(|i| a[i].plus(&b[i]))
}

fn scale<T: Number>(a: &[T; 3], s: &T) -> [T; 3] {
    [0, 1, 2].map(|i| a[i].times(s))
}

fn dot<T: Number>(a: &[T; 3], b: &[T; 3]) -> T {
    a[0].times(&b[0]).plus(&a[1].times(&b[1])).plus(&a[2].times(&b[2]))
}

fn cross<T: Number>(a: &[T; 3], b: &[T; 3]) -> [T; 3] {
    [
        a[1].times(&b[2]).minus(&a[2].times(&b[1])),
        a[2].times(&b[0]).minus(&a[0].times(&b[2])),
        a[0].times(&b[1]).minus(&a[1].times(&b[0])),
    ]
}

fn det2<T: Number>(m: &[[T; 2]; 2]) -> T {
    m[0][0].times(&m[1][1]).minus(&m[0][1].times(&m[1][0]))
}

/// The determinant of the rows `m`.
fn det3<T: Number>(m: &[[T; 3]; 3]) -> T {
    dot(&m[0], &cross(&m[1], &m[2]))
}

/// The determinant of the rows `m`, expanded along the first row.
fn det4<T: Number>(m: &[[T; 4]; 4]) -> T {
    let mut det = T::from_f64(0.0);
    for skip in 0..4 {
        let minor = [1, 2, 3].map(|r| {
            let mut cols = (0..4).filter(|&c| c != skip);
            [0, 1, 2].map(|_| m[r][cols.next().unwrap()].clone())
        });
        let term = m[0][skip].times(&det3(&minor));
        det = if skip % 2 == 0 { det.plus(&term) } else { det.minus(&term) };
    }
    det
}

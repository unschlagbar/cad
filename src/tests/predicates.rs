use std::cmp::Ordering;

use super::Random;
use crate::math::Vec3;
use crate::math::predicates::{
    Point, Sign, compare_on, orient2d_approx, orient2d_points, orient3d, orient3d_points,
};

fn explicit(p: Vec3) -> Point {
    Point::Explicit(p)
}

fn sign_i128(x: i128) -> Sign {
    match x.cmp(&0) {
        Ordering::Less => Sign::Negative,
        Ordering::Equal => Sign::Zero,
        Ordering::Greater => Sign::Positive,
    }
}

/// Shewchuk's near-collinear grid: `a` moved by ulps next to the line
/// through `b` and `c`. Scaled by 2^53 every coordinate is an integer, so
/// i128 gives the exact answer.
#[test]
fn orient2d_near_collinear_grid() {
    let (b, c) = ([12.0, 12.0], [24.0, 24.0]);
    let scaled = |x: f64| (x * 2f64.powi(53)) as i128;
    let (mut naive_wrong, mut zeros) = (0, 0);
    for i in 0..64 {
        for j in 0..64 {
            let mut a = [0.5, 0.5];
            for _ in 0..i {
                a[0] = f64::next_up(a[0]);
            }
            for _ in 0..j {
                a[1] = f64::next_up(a[1]);
            }
            let exact = sign_i128(
                (scaled(b[0]) - scaled(a[0])) * (scaled(c[1]) - scaled(a[1]))
                    - (scaled(b[1]) - scaled(a[1])) * (scaled(c[0]) - scaled(a[0])),
            );
            let naive = Sign::of((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]));
            naive_wrong += (naive != exact) as u32;
            zeros += (exact == Sign::Zero) as u32;
            let [a, b, c] = [a, b, c].map(|p| explicit(Vec3::new(p[0], p[1], 0.0)));
            assert_eq!(orient2d_points(2, [&a, &b, &c]), exact, "a moved by {i}, {j} ulps");
        }
    }
    assert!(naive_wrong > 0, "the grid must defeat plain f64");
    assert!(zeros > 0);
}

/// Points a unit off a plane of large integer points: the products are
/// around 2^117, the answer is (u × v)·δ, exact in i128.
#[test]
fn orient3d_near_coplanar() {
    let mut random = Random(1);
    let mut naive_wrong = 0;
    for _ in 0..2000 {
        let a = [0; 3].map(|_| random.integer(1 << 20));
        let u = [0; 3].map(|_| random.integer(1 << 20));
        let v = [0; 3].map(|_| random.integer(1 << 20));
        let (s, t) = (random.integer(1 << 18), random.integer(1 << 18));
        let delta = random.integer(2);
        let mut d = [0, 1, 2].map(|k| a[k] + s * u[k] + t * v[k]);
        d[2] += delta;
        let [ui, vi] = [u, v].map(|w| w.map(|x| x as i128));
        let exact = sign_i128((ui[0] * vi[1] - ui[1] * vi[0]) * delta as i128);

        let to_vec = |p: [i64; 3]| Vec3::new(p[0] as f64, p[1] as f64, p[2] as f64);
        let (a, b, c, d) = (
            to_vec(a),
            to_vec([0, 1, 2].map(|k| a[k] + u[k])),
            to_vec([0, 1, 2].map(|k| a[k] + v[k])),
            to_vec(d),
        );
        assert_eq!(orient3d(a, b, c, d), exact);
        let naive = Sign::of((b - a).cross(c - a).dot(d - a));
        naive_wrong += (naive != exact) as u32;
    }
    assert!(naive_wrong > 0, "the cases must defeat plain f64");
}

#[test]
fn orient3d_signs_and_permutations() {
    let p = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z];
    assert_eq!(orient3d(p[0], p[1], p[2], p[3]), Sign::Positive);
    assert_eq!(orient3d(p[0], p[1], p[2], -p[3]), Sign::Negative);
    assert_eq!(orient3d(p[0], p[1], p[2], Vec3::new(3.0, -7.0, 0.0)), Sign::Zero);

    let mut random = Random(2);
    for _ in 0..500 {
        let [a, b, c, d] = [0; 4].map(|_| random.point(10.0));
        let s = orient3d(a, b, c, d);
        assert_eq!(orient3d(b, a, c, d), -s);
        assert_eq!(orient3d(b, c, a, d), s);
        assert_eq!(orient3d(a, b, d, c), -s);
    }
}

/// A line through two random points and a plane through three.
fn random_lpi(random: &mut Random) -> ([Vec3; 2], [Vec3; 3], Point) {
    loop {
        let line = [random.point(100.0), random.point(100.0)];
        let plane = [random.point(100.0), random.point(100.0), random.point(100.0)];
        if let Some(point) = Point::lpi(line, plane) {
            return (line, plane, point);
        }
    }
}

#[test]
fn lpi_lies_exactly_on_its_line_and_plane() {
    let mut random = Random(3);
    for _ in 0..500 {
        let (line, plane, point) = random_lpi(&mut random);
        let [r, s, t] = plane.map(explicit);
        assert_eq!(orient3d_points([&r, &s, &t, &point]), Sign::Zero);
        let [p, q] = line.map(explicit);
        for drop in 0..3 {
            assert_eq!(orient2d_points(drop, [&p, &q, &point]), Sign::Zero);
            assert_eq!(orient2d_points(drop, [&point, &p, &q]), Sign::Zero);
        }
    }
}

/// The same, through other points of the line and the plane than the
/// point is made from, so the arithmetic decides it and not how the point
/// is made. Integer coordinates keep those other points exact.
#[test]
fn lpi_lies_exactly_on_other_points_of_its_line_and_plane() {
    let mut random = Random(12);
    let mut integer_point = || Vec3::new(random.integer(1000) as f64, random.integer(1000) as f64, random.integer(1000) as f64);
    let mut checked = 0;
    for _ in 0..500 {
        let line = [integer_point(), integer_point()];
        let plane = [integer_point(), integer_point(), integer_point()];
        let Some(point) = Point::lpi(line, plane) else {
            continue;
        };
        let [p, q] = line;
        let [r, s, t] = plane;
        let further = explicit(q + (q - p));
        let across = explicit(s + t - r);
        let [r, s] = [r, s].map(explicit);
        assert_eq!(orient3d_points([&r, &s, &across, &point]), Sign::Zero);
        for drop in 0..3 {
            assert_eq!(orient2d_points(drop, [&explicit(p), &further, &point]), Sign::Zero);
        }
        checked += 1;
    }
    assert!(checked > 400);
}

/// The filter on boxes answers only what the exact predicate answers, and
/// answers most of what is not close.
#[test]
fn orient2d_approx_agrees_with_the_exact_sign() {
    let mut random = Random(13);
    let (mut answered, mut total) = (0, 0);
    for round in 0..2000 {
        let points: [Point; 3] = [0, 1, 2].map(|k| {
            if (round >> k) & 1 == 0 {
                explicit(random.point(100.0))
            } else {
                random_lpi(&mut random).2
            }
        });
        // Every few rounds a point on the line of the first two.
        let points = if round % 4 == 0 {
            let [a, b, _] = points.each_ref().map(Point::to_vec3);
            let (_, _, lpi) = random_lpi(&mut random);
            let on = Point::lpi([a, b], [lpi.to_vec3(), random.point(100.0), random.point(100.0)]);
            let [p, q, r] = points;
            [p, q, on.unwrap_or(r)]
        } else {
            points
        };
        for drop in 0..3 {
            let exact = orient2d_points(drop, points.each_ref());
            if let Some(sign) = orient2d_approx(drop, points.each_ref().map(Point::approx)) {
                assert_eq!(sign, exact, "round {round}");
                answered += 1;
            }
            total += 1;
        }
    }
    assert!(answered * 10 > total * 7, "{answered} of {total}");
}

#[test]
fn lpi_is_near_its_rounded_solution() {
    let mut random = Random(4);
    for _ in 0..500 {
        let ([p, q], [r, s, t], point) = random_lpi(&mut random);
        let n = (s - r).cross(t - r);
        let denominator = n.dot(q - p);
        // Well-conditioned only: the f64 solution is then close.
        if denominator.abs() < 1e-3 * n.length() * (q - p).length() {
            continue;
        }
        let rounded = p + (q - p) * (n.dot(r - p) / denominator);
        let exact = point.to_vec3();
        assert!((exact - rounded).length() < 1e-9 * (1.0 + rounded.length()));
    }
}

#[test]
fn parallel_line_and_plane_have_no_lpi() {
    let plane = [Vec3::ZERO, Vec3::X, Vec3::Y];
    assert!(Point::lpi([Vec3::Z, Vec3::new(1.0, 1.0, 1.0)], plane).is_none());
    let collinear = [Vec3::ZERO, Vec3::X, Vec3::X * 2.0];
    assert!(Point::lpi([Vec3::Z, -Vec3::Z], collinear).is_none());
}

#[test]
fn tpi_lies_exactly_on_its_planes() {
    let mut random = Random(5);
    for _ in 0..300 {
        let planes = [0; 3].map(|_| [0; 3].map(|_| random.point(100.0)));
        let Some(point) = Point::tpi(planes) else {
            continue;
        };
        for plane in planes {
            let [a, b, c] = plane.map(explicit);
            assert_eq!(orient3d_points([&a, &b, &point, &c]), Sign::Zero);
        }
    }
}

/// The line `p q` crosses a plane where that plane meets two planes that
/// contain `p` and `q`: an LPI and a TPI of the same point, built differently.
#[test]
fn lpi_and_tpi_of_one_point_compare_equal() {
    let mut random = Random(6);
    for _ in 0..300 {
        let (line @ [p, q], plane, lpi) = random_lpi(&mut random);
        let [r1, r2] = [random.point(100.0), random.point(100.0)];
        let Some(tpi) = Point::tpi([plane, [p, q, r1], [p, q, r2]]) else {
            continue;
        };
        let reversed = Point::lpi([line[1], line[0]], plane).unwrap();
        for axis in 0..3 {
            assert_eq!(compare_on(axis, &lpi, &tpi), Ordering::Equal);
            assert_eq!(compare_on(axis, &tpi, &lpi), Ordering::Equal);
            assert_eq!(compare_on(axis, &lpi, &reversed), Ordering::Equal);
        }
    }
}

#[test]
fn compare_on_matches_rounded_positions() {
    let mut random = Random(7);
    for _ in 0..500 {
        let (_, _, a) = random_lpi(&mut random);
        let b = explicit(random.point(100.0));
        for axis in 0..3 {
            let (x, y) = (a.to_vec3().to_array()[axis], b.to_vec3().to_array()[axis]);
            if (x - y).abs() > 1e-6 * (1.0 + x.abs()) {
                assert_eq!(compare_on(axis, &a, &b), x.total_cmp(&y));
                assert_eq!(compare_on(axis, &b, &a), y.total_cmp(&x));
            }
        }
    }
    let origin = Point::lpi([-Vec3::Z, Vec3::Z], [Vec3::X, Vec3::Y, -Vec3::X]).unwrap();
    for axis in 0..3 {
        assert_eq!(compare_on(axis, &origin, &explicit(Vec3::ZERO)), Ordering::Equal);
    }
}

/// Lines crossing one plane give implicit points that are exactly coplanar:
/// the four-implicit-point path of orient3d.
#[test]
fn implicit_points_on_one_plane_are_coplanar() {
    let mut random = Random(8);
    for _ in 0..100 {
        let plane = [0; 3].map(|_| random.point(100.0));
        let points: Vec<Point> = (0..4)
            .filter_map(|_| Point::lpi([random.point(100.0), random.point(100.0)], plane))
            .collect();
        let [a, b, c, d] = &points[..] else {
            continue;
        };
        assert_eq!(orient3d_points([a, b, c, d]), Sign::Zero);
        let off = explicit(random.point(100.0));
        assert_eq!(orient3d_points([a, b, c, &off]), orient3d_points([&off, c, b, a]));
    }
}

/// Points where a third plane meets the line of two fixed ones are exactly
/// collinear in every projection: the all-implicit path of orient2d.
#[test]
fn implicit_points_on_one_line_are_collinear() {
    let mut random = Random(9);
    for _ in 0..100 {
        let [first, second] = [0; 2].map(|_| [0; 3].map(|_| random.point(100.0)));
        let points: Vec<Point> = (0..3)
            .filter_map(|_| Point::tpi([first, second, [0; 3].map(|_| random.point(100.0))]))
            .collect();
        let [a, b, c] = &points[..] else {
            continue;
        };
        for drop in 0..3 {
            assert_eq!(orient2d_points(drop, [a, b, c]), Sign::Zero);
        }
    }
}

/// Away from degeneracy, every path agrees with orient3d on rounded positions.
#[test]
fn implicit_orientations_match_rounded_ones() {
    let mut random = Random(10);
    let mut checked = 0;
    for round in 0..400 {
        let points: [Point; 4] = [0, 1, 2, 3].map(|k| {
            if (round >> k) & 1 == 0 {
                explicit(random.point(100.0))
            } else {
                random_lpi(&mut random).2
            }
        });
        let [a, b, c, d] = points.each_ref().map(Point::to_vec3);
        let det = (b - a).cross(c - a).dot(d - a);
        let scale = (b - a).length() * (c - a).length() * (d - a).length();
        if det.abs() < 1e-6 * scale {
            continue;
        }
        let [pa, pb, pc, pd] = points.each_ref();
        assert_eq!(orient3d_points([pa, pb, pc, pd]), Sign::of(det), "round {round}");
        let det2 = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        let scale2 = (b - a).length() * (c - a).length();
        if det2.abs() > 1e-6 * scale2 {
            assert_eq!(orient2d_points(2, [pa, pb, pc]), Sign::of(det2), "round {round}");
        }
        checked += 1;
    }
    assert!(checked > 300);
}

/// One explicit point among implicit ones, at every position: a swap of two
/// points flips the sign, as it does for explicit points.
#[test]
fn mixed_orientations_flip_under_swaps() {
    let mut random = Random(11);
    for _ in 0..200 {
        let mut points: Vec<Point> = (0..3).map(|_| random_lpi(&mut random).2).collect();
        points.push(explicit(random.point(100.0)));
        let s = orient3d_points([&points[0], &points[1], &points[2], &points[3]]);
        if s == Sign::Zero {
            continue;
        }
        for e in 0..4 {
            let mut order = [0, 1, 2, 3];
            order.swap(3, e);
            let swapped = if e == 3 { s } else { -s };
            let [a, b, c, d] = order.map(|k| &points[k]);
            assert_eq!(orient3d_points([a, b, c, d]), swapped, "explicit at {e}");
        }
        let s2 = orient2d_points(1, [&points[0], &points[1], &points[3]]);
        assert_eq!(orient2d_points(1, [&points[3], &points[1], &points[0]]), -s2);
        assert_eq!(orient2d_points(1, [&points[1], &points[3], &points[0]]), s2);
    }
}

/// Edges of a quad whose corners lie exactly in one plane cross a face on
/// the line where the quad's plane meets it, and so does an edge of the face
/// crossing the quad's triangles; a corner off the plane breaks that.
#[test]
fn edges_of_a_planar_quad_cross_a_face_in_line() {
    let mut random = Random(12);
    let mut zero = 0;
    for round in 0..200 {
        // Integer corners on the plane z = 2x - y + 3, far from the face's.
        let corner = |random: &mut Random| {
            let (x, y) = (random.integer(50) as f64, random.integer(50) as f64);
            Vec3::new(x, y, 2.0 * x - y + 3.0)
        };
        let [a, b, c, mut d] = [0; 4].map(|_| corner(&mut random));
        let planar = round % 2 == 0;
        if !planar {
            d.z += 1.0;
        }
        let face = [Vec3::new(-100.0, -100.0, 0.5), Vec3::new(100.0, -100.0, 0.5), Vec3::new(0.0, 100.0, 0.5)];
        let crossings = [[a, b], [d, c], [b, d]].map(|line| Point::lpi(line, face));
        let edge = Point::lpi([face[0], face[1]], [b, d, a]);
        let [Some(p), Some(q), Some(r)] = &crossings else {
            continue;
        };
        for drop in 0..3 {
            let rule = orient2d_points(drop, [p, q, r]);
            let rounded = [p, q, r].map(|x| x.to_vec3().to_array());
            if planar {
                assert_eq!(rule, Sign::Zero);
                zero += 1;
            } else {
                // Off the plane, the corners make the crossings bend by far more than rounding.
                let axes = [(drop + 1) % 3, (drop + 2) % 3];
                let [u, v, w] = rounded.map(|x| axes.map(|k| x[k]));
                let det = (v[0] - u[0]) * (w[1] - u[1]) - (v[1] - u[1]) * (w[0] - u[0]);
                if det.abs() > 1e-6 {
                    assert_eq!(rule, Sign::of(det));
                }
            }
        }
        if let (true, Some(e)) = (planar, &edge) {
            let on_face = [[a, b], [b, d]].map(|line| Point::lpi(line, face));
            if let [Some(x), Some(y)] = &on_face {
                assert_eq!(orient2d_points(2, [e, x, y]), Sign::Zero);
            }
        }
    }
    assert!(zero > 100);
}

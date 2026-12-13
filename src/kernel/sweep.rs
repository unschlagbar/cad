//! Solids swept from a sketch's region, in the sketch's own frame (the
//! region in the XY plane): an extrude along Z, a revolve around a line of
//! the sketch.

use std::collections::HashMap;
use std::f64::consts::TAU;

use super::cdt::fill;
use super::primitives::circle_segments;
use super::region::{Piece, PieceShape, Region};
use super::{Face, Mesh, Surface, Triangle};
use crate::math::Vec3;

/// Where a face of a swept solid comes from, which names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The cap where the sweep starts.
    Start,
    /// The cap where it ends.
    End,
    /// The side swept from the sketch curve with this tag.
    Side(u32),
}

pub struct Swept {
    pub mesh: Mesh,
    /// Each face's origin, by face index.
    pub origins: Vec<Origin>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevolveError {
    /// The region lies on both sides of the axis.
    CrossesAxis,
}

/// The region swept from `z = from` to `z = to` (`from < to`). Faces: the
/// start cap (-Z), the end cap (+Z), then the sides: a `Plane` from a line,
/// a `Cylinder` from an arc.
pub fn extrude(region: &Region, from: f64, to: f64, tolerance: f64) -> Swept {
    assert!(from < to, "an extrude needs a length");
    let profile = Profile::new(region, tolerance);
    let mut faces = Faces::new(&[
        Surface::Plane { origin: Vec3::new(0.0, 0.0, from), normal: -Vec3::Z },
        Surface::Plane { origin: Vec3::new(0.0, 0.0, to), normal: Vec3::Z },
    ]);
    let n = profile.points.len() as u32;
    let points: Vec<Vec3> = (profile.points.iter().map(|p| Vec3::new(p[0], p[1], from)))
        .chain(profile.points.iter().map(|p| Vec3::new(p[0], p[1], to)))
        .collect();
    let mut triangles = Vec::new();
    for (p, q, piece) in profile.chords() {
        let face = faces.side(piece, || match piece.shape {
            PieceShape::Line => {
                let at = Vec3::new(piece.from[0], piece.from[1], 0.0);
                Face::new(Surface::Plane { origin: at, normal: lift(right_of(piece)) })
            }
            PieceShape::Arc { center, sweep, .. } => Face {
                surface: Surface::Cylinder { origin: lift(center), normals: Surface::UNPLACED },
                reversed: sweep < 0.0,
            },
        });
        // The region lies left of each loop, so a side faces right of it.
        triangles.push(Triangle { points: [p, q, q + n], face });
        triangles.push(Triangle { points: [p, q + n, p + n], face });
    }
    for [a, b, c] in fill(&profile.points, &profile.rings()) {
        triangles.push(Triangle { points: [a, c, b], face: 0 });
        triangles.push(Triangle { points: [a + n, b + n, c + n], face: 1 });
    }
    faces.finish(points, triangles)
}

/// The region turned by `angle` (in `(0, TAU]`) around the line through
/// `axis.0` along `axis.1`, counter-clockwise seen from where that points.
/// Faces: a cap at each end unless the turn is full, then the sides: a
/// `Plane` from a line at right angles to the axis, a `Cylinder` from one
/// along it, a `Cone` from any other line, a `Sphere` from an arc centred on
/// the axis, a `Torus` from any other. The region may touch the axis, not
/// cross it.
pub fn revolve(region: &Region, axis: ([f64; 2], [f64; 2]), angle: f64, tolerance: f64) -> Result<Swept, RevolveError> {
    assert!(angle > 0.0 && angle <= TAU, "a revolve turns by up to a full turn");
    // Half the tolerance each to the profile's chords and the turn's.
    let profile = Profile::new(region, tolerance / 2.0);
    let (a, u) = (axis.0, normalize(axis.1));
    let extent = profile.points.iter().fold(1.0, |m: f64, p| m.max(p[0].abs()).max(p[1].abs()));
    let eps = 1e-9 * extent;
    let sides: Vec<f64> = profile.points.iter().map(|&p| cross(u, sub(p, a))).collect();
    let side = match (sides.iter().any(|&s| s > eps), sides.iter().any(|&s| s < -eps)) {
        (true, true) => return Err(RevolveError::CrossesAxis),
        (false, true) => -1.0,
        _ => 1.0,
    };
    // The frame of the turn: `e` points from the axis to the region, `w`
    // is where the region turns first.
    let e = [-u[1] * side, u[0] * side];
    let (origin, along_axis, radial) = (lift(a), lift(u), lift(e));
    let w = along_axis.cross(radial);
    let normals = [radial, w, along_axis];
    // A point's place along the axis and distance from it toward the
    // region; within `eps` of the axis it lies on it.
    let place = |p: [f64; 2]| {
        let d = sub(p, a);
        let rho = dot(d, e);
        (dot(d, u), if rho.abs() <= eps { 0.0 } else { rho })
    };
    let places: Vec<(f64, f64)> = profile.points.iter().map(|&p| place(p)).collect();

    // The turn's stations, on the grid a full circle through the farthest point takes.
    let farthest = places.iter().map(|&(_, rho)| rho).fold(0.0, f64::max);
    let n = circle_segments(farthest, tolerance / 2.0);
    let step = TAU / f64::from(n);
    let full = angle == TAU;
    let mut angles = vec![0.0];
    angles.extend((1..n).map(|k| TAU * f64::from(k) / f64::from(n)).take_while(|&t| t < angle - step * 1e-3));
    if !full {
        angles.push(angle);
    }

    // Points: one per profile point on the axis, else one per station.
    let mut points = Vec::new();
    let index: Vec<Vec<u32>> = places
        .iter()
        .map(|&(along, rho)| {
            let at = |t: f64| {
                let (sin, cos) = t.sin_cos();
                origin + along_axis * along + (radial * cos + w * sin) * rho
            };
            let first = points.len() as u32;
            if rho == 0.0 {
                points.push(at(0.0));
                vec![first; angles.len()]
            } else {
                points.extend(angles.iter().map(|&t| at(t)));
                (first..points.len() as u32).collect()
            }
        })
        .collect();

    let caps: &[Surface] = match full {
        true => &[],
        false => &[
            Surface::Plane { origin, normal: -w },
            Surface::Plane { origin, normal: (w * angle.cos() - radial * angle.sin()) },
        ],
    };
    let mut faces = Faces::new(caps);
    let mut triangles = Vec::new();
    // Seen from +Z the profile turns toward +Z when `w` does; else every
    // triangle runs the other way.
    let turned = w.z < 0.0;
    let mut push = |mut points: [u32; 3], face: u32| {
        if points[0] != points[1] && points[1] != points[2] && points[2] != points[0] {
            if turned {
                points.swap(1, 2);
            }
            triangles.push(Triangle { points, face });
        }
    };
    let stations = angles.len() - usize::from(!full);
    for (p, q, piece) in profile.chords() {
        let ((ap, rp), (aq, rq)) = (places[p as usize], places[q as usize]);
        if rp == 0.0 && rq == 0.0 {
            continue;
        }
        let face = faces.side(piece, || {
            let right = lift(right_of(piece));
            let surface = match piece.shape {
                PieceShape::Line if (rq - rp).abs() <= 1e-9 * (aq - ap).abs() => Surface::Cylinder { origin, normals },
                PieceShape::Line if (aq - ap).abs() <= 1e-9 * (rq - rp).abs() => {
                    return Face::new(Surface::Plane { origin: lift(piece.from), normal: right });
                }
                PieceShape::Line => {
                    let slope = (rq - rp) / (aq - ap);
                    Surface::Cone { apex: origin + along_axis * (ap - rp / slope), normals, slope: slope.abs() }
                }
                // A centre across the axis gives a negative `major`: the
                // tube's centre nearest a point lies across the axis from it.
                PieceShape::Arc { center, .. } => match place(center) {
                    (along, 0.0) => Surface::Sphere { center: origin + along_axis * along, normals },
                    (along, major) => Surface::Torus { center: origin + along_axis * along, normals, major },
                },
            };
            let reversed = surface.normal_at(lift(middle(piece))).is_some_and(|n| n.dot(right) < 0.0);
            Face { surface, reversed }
        });
        let (ip, iq) = (&index[p as usize], &index[q as usize]);
        for k in 0..stations {
            let next = (k + 1) % angles.len();
            push([ip[k], iq[k], iq[next]], face);
            push([ip[k], iq[next], ip[next]], face);
        }
    }
    if !full {
        let last = angles.len() - 1;
        for [a, b, c] in fill(&profile.points, &profile.rings()) {
            let [a, b, c] = [a, b, c].map(|i| &index[i as usize]);
            push([a[0], c[0], b[0]], 0);
            push([a[last], b[last], c[last]], 1);
        }
    }
    Ok(faces.finish(points, triangles))
}

/// A region's loops tessellated, their points each once (loops may share
/// one), with the piece that leaves each.
struct Profile<'a> {
    points: Vec<[f64; 2]>,
    loops: Vec<Vec<(u32, &'a Piece)>>,
}

impl<'a> Profile<'a> {
    fn new(region: &'a Region, tolerance: f64) -> Self {
        let mut points = Vec::new();
        let mut index: HashMap<[u64; 2], u32> = HashMap::new();
        let loops = region
            .loops()
            .map(|l| {
                (l.polygon(tolerance).into_iter())
                    .map(|(p, piece)| {
                        let i = *index.entry(p.map(f64::to_bits)).or_insert_with(|| {
                            points.push(p);
                            points.len() as u32 - 1
                        });
                        (i, &l.pieces[piece])
                    })
                    .collect()
            })
            .collect();
        Self { points, loops }
    }

    /// Each chord from point to point, with the piece it lies on.
    fn chords(&self) -> impl Iterator<Item = (u32, u32, &'a Piece)> + '_ {
        self.loops.iter().flat_map(|l| (0..l.len()).map(|k| (l[k].0, l[(k + 1) % l.len()].0, l[k].1)))
    }

    fn rings(&self) -> Vec<Vec<u32>> {
        self.loops.iter().map(|l| l.iter().map(|&(i, _)| i).collect()).collect()
    }
}

/// The faces of a swept solid: its caps, then a side per curve and way
/// round, since a curve's pieces share its surface.
struct Faces {
    faces: Vec<Face>,
    origins: Vec<Origin>,
    sides: HashMap<(u32, bool), u32>,
}

impl Faces {
    fn new(caps: &[Surface]) -> Self {
        Self {
            faces: caps.iter().map(|&surface| Face::new(surface)).collect(),
            origins: [Origin::Start, Origin::End][..caps.len()].to_vec(),
            sides: HashMap::new(),
        }
    }

    fn side(&mut self, piece: &Piece, face: impl FnOnce() -> Face) -> u32 {
        let forward = match piece.shape {
            PieceShape::Line => sub(piece.to, piece.from) > [0.0, 0.0],
            PieceShape::Arc { sweep, .. } => sweep > 0.0,
        };
        *self.sides.entry((piece.tag, forward)).or_insert_with(|| {
            self.faces.push(face());
            self.origins.push(Origin::Side(piece.tag));
            self.faces.len() as u32 - 1
        })
    }

    fn finish(self, points: Vec<Vec3>, triangles: Vec<Triangle>) -> Swept {
        Swept { mesh: Mesh::new(points, triangles, self.faces), origins: self.origins }
    }
}

/// The unit normal right of where a piece runs, at its middle.
fn right_of(piece: &Piece) -> [f64; 2] {
    let tangent = match piece.shape {
        PieceShape::Line => sub(piece.to, piece.from),
        PieceShape::Arc { start, sweep, .. } => {
            let (sin, cos) = (start + sweep / 2.0).sin_cos();
            [-sin * sweep.signum(), cos * sweep.signum()]
        }
    };
    normalize([tangent[1], -tangent[0]])
}

fn middle(piece: &Piece) -> [f64; 2] {
    match piece.shape {
        PieceShape::Line => [(piece.from[0] + piece.to[0]) / 2.0, (piece.from[1] + piece.to[1]) / 2.0],
        PieceShape::Arc { center, radius, start, sweep } => {
            let (sin, cos) = (start + sweep / 2.0).sin_cos();
            [center[0] + radius * cos, center[1] + radius * sin]
        }
    }
}

fn lift(p: [f64; 2]) -> Vec3 {
    Vec3::new(p[0], p[1], 0.0)
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn normalize(a: [f64; 2]) -> [f64; 2] {
    let length = a[0].hypot(a[1]);
    [a[0] / length, a[1] / length]
}

//! A solid swept from a sketch's region along the sketch's normal, in the
//! sketch's own frame: the region in the XY plane, the sweep along Z.

use std::collections::HashMap;

use super::cdt::fill;
use super::region::{PieceShape, Region};
use super::{Face, Mesh, Surface, Triangle};
use crate::math::Vec3;

/// Where a face of an extrude comes from, which names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The cap at the lower end, facing -Z.
    Start,
    /// The cap at the upper end, facing +Z.
    End,
    /// The side swept from the sketch curve with this tag.
    Side(u32),
}

pub struct Extruded {
    pub mesh: Mesh,
    /// Each face's origin, by face index.
    pub origins: Vec<Origin>,
}

/// The region swept from `z = from` to `z = to` (`from < to`), its arcs
/// tessellated to `tolerance` on the grid of `Loop::polygon`.
pub fn extrude(region: &Region, from: f64, to: f64, tolerance: f64) -> Extruded {
    assert!(from < to, "an extrude needs a length");
    let mut origins = vec![Origin::Start, Origin::End];
    let mut faces = vec![
        Face::new(Surface::Plane { origin: Vec3::new(0.0, 0.0, from), normal: -Vec3::Z }),
        Face::new(Surface::Plane { origin: Vec3::new(0.0, 0.0, to), normal: Vec3::Z }),
    ];
    // A side face per curve and way round, since a curve's pieces share its surface.
    let mut sides: HashMap<(u32, bool), u32> = HashMap::new();

    // The profile's points, each once: loops of one region may share a point.
    let mut flat: Vec<[f64; 2]> = Vec::new();
    let mut index: HashMap<[u64; 2], u32> = HashMap::new();
    let mut loops: Vec<Vec<(u32, u32)>> = Vec::new();
    for l in region.loops() {
        let mut ring = Vec::new();
        for (p, piece) in l.polygon(tolerance) {
            let i = *index.entry(p.map(f64::to_bits)).or_insert_with(|| {
                flat.push(p);
                flat.len() as u32 - 1
            });
            let piece = &l.pieces[piece];
            let (forward, surface, reversed) = match piece.shape {
                PieceShape::Line => {
                    let d = [piece.to[0] - piece.from[0], piece.to[1] - piece.from[1]];
                    let outward = Vec3::new(d[1], -d[0], 0.0).normalize();
                    let at = Vec3::new(piece.from[0], piece.from[1], 0.0);
                    (d > [0.0, 0.0], Surface::Plane { origin: at, normal: outward }, false)
                }
                PieceShape::Arc { center, sweep, .. } => {
                    let origin = Vec3::new(center[0], center[1], 0.0);
                    (sweep > 0.0, Surface::Cylinder { origin, normals: Surface::UNPLACED }, sweep < 0.0)
                }
            };
            let face = *sides.entry((piece.tag, forward)).or_insert_with(|| {
                faces.push(Face { surface, reversed });
                origins.push(Origin::Side(piece.tag));
                faces.len() as u32 - 1
            });
            ring.push((i, face));
        }
        loops.push(ring);
    }

    let n = flat.len() as u32;
    let points: Vec<Vec3> = (flat.iter().map(|p| Vec3::new(p[0], p[1], from)))
        .chain(flat.iter().map(|p| Vec3::new(p[0], p[1], to)))
        .collect();
    let mut triangles = Vec::new();
    // The region lies left of each loop, so a side faces right of it.
    for ring in &loops {
        for (k, &(p, face)) in ring.iter().enumerate() {
            let q = ring[(k + 1) % ring.len()].0;
            triangles.push(Triangle { points: [p, q, q + n], face });
            triangles.push(Triangle { points: [p, q + n, p + n], face });
        }
    }
    let rings: Vec<Vec<u32>> = loops.iter().map(|ring| ring.iter().map(|&(i, _)| i).collect()).collect();
    for [a, b, c] in fill(&flat, &rings) {
        triangles.push(Triangle { points: [a, c, b], face: 0 });
        triangles.push(Triangle { points: [a + n, b + n, c + n], face: 1 });
    }
    Extruded { mesh: Mesh::new(points, triangles, faces), origins }
}

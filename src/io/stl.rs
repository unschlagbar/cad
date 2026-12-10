//! STL: binary (an 80-byte header, a triangle count, then 50 bytes per
//! triangle: a normal, three points, two attribute bytes), or ASCII
//! (`facet ... outer loop vertex x y z ... endloop endfacet`). Normals are
//! ignored when read; the points' order gives a triangle's facing.

use super::{Error, Triangles, format_error, number, text};
use crate::math::Vec3;

/// A binary STL of the triangles, each with its unit normal (zero for one
/// without area).
pub fn write(triangles: impl ExactSizeIterator<Item = [Vec3; 3]>) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(84 + 50 * triangles.len());
    bytes.extend([0; 80]);
    bytes.extend((triangles.len() as u32).to_le_bytes());
    for [a, b, c] in triangles {
        let normal = (b - a).cross(c - a);
        let length = normal.length();
        let normal = if length > 0.0 { normal * (1.0 / length) } else { Vec3::ZERO };
        for p in [normal, a, b, c] {
            bytes.extend(p.to_f32().iter().flat_map(|x| x.to_le_bytes()));
        }
        bytes.extend([0, 0]);
    }
    bytes
}

pub fn parse(bytes: &[u8]) -> Result<Triangles, Error> {
    // A binary file may start with "solid" too, so its size decides.
    if let Some(count) = bytes.get(80..84) {
        let count = u32::from_le_bytes(count.try_into().unwrap()) as usize;
        if bytes.len() == 84 + 50 * count {
            return Ok(binary(&bytes[84..], count));
        }
    }
    if bytes.trim_ascii_start().starts_with(b"solid") {
        return ascii(text(bytes)?);
    }
    Err(format_error("neither binary nor ASCII STL"))
}

fn binary(records: &[u8], count: usize) -> Triangles {
    let mut mesh = Triangles {
        points: Vec::with_capacity(3 * count),
        triangles: Vec::with_capacity(count),
    };
    for record in records.as_chunks::<50>().0 {
        let float = |i: usize| f32::from_le_bytes(record[i..i + 4].try_into().unwrap()) as f64;
        let first = mesh.points.len() as u32;
        for corner in 0..3 {
            let at = 12 + 12 * corner;
            mesh.points.push(Vec3::new(float(at), float(at + 4), float(at + 8)));
        }
        mesh.triangles.push([first, first + 1, first + 2]);
    }
    mesh
}

fn ascii(text: &str) -> Result<Triangles, Error> {
    let mut mesh = Triangles::default();
    let mut corners = Vec::with_capacity(3);
    for (i, line) in text.lines().enumerate() {
        let mut tokens = line.split_ascii_whitespace();
        match tokens.next() {
            Some("vertex") => {
                let [x, y, z] = [(); 3].map(|_| number(tokens.next(), i + 1));
                corners.push(mesh.points.len() as u32);
                mesh.points.push(Vec3::new(x?, y?, z?));
            }
            Some("endloop") => {
                if corners.len() < 3 {
                    return Err(format_error(format_args!("line {}: a loop of fewer than 3 points", i + 1)));
                }
                mesh.polygon(&corners);
                corners.clear();
            }
            _ => {}
        }
    }
    Ok(mesh)
}

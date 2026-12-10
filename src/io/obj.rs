//! OBJ: `v x y z` points and `f` polygons of 1-based indices, negative ones
//! counting back from the last point, each perhaps followed by `/vt/vn`.

use super::{Error, Triangles, format_error, number, text};
use crate::math::Vec3;

pub fn parse(bytes: &[u8]) -> Result<Triangles, Error> {
    let mut mesh = Triangles::default();
    let mut corners = Vec::new();
    for (i, line) in text(bytes)?.lines().enumerate() {
        let line_number = i + 1;
        let mut tokens = line.split_ascii_whitespace();
        match tokens.next() {
            Some("v") => {
                let [x, y, z] = [(); 3].map(|_| number(tokens.next(), line_number));
                mesh.points.push(Vec3::new(x?, y?, z?));
            }
            Some("f") => {
                corners.clear();
                for token in tokens {
                    let index = token.split('/').next().and_then(|t| t.parse::<i64>().ok());
                    let count = mesh.points.len() as i64;
                    let point = match index {
                        Some(i) if i > 0 && i <= count => i - 1,
                        Some(i) if i < 0 && -i <= count => count + i,
                        _ => return Err(format_error(format_args!("line {line_number}: no point {token}"))),
                    };
                    corners.push(point as u32);
                }
                if corners.len() < 3 {
                    return Err(format_error(format_args!("line {line_number}: a face of fewer than 3 points")));
                }
                mesh.polygon(&corners);
            }
            _ => {}
        }
    }
    Ok(mesh)
}

//! PLY: a text header of elements and their properties, then the elements'
//! values as text or binary of either byte order. Points come from the
//! `x`, `y`, `z` of `vertex`, polygons from the list `vertex_indices` (or
//! `vertex_index`) of `face`; other elements and properties are skipped.

use super::{Error, Triangles, format_error};
use crate::math::Vec3;

#[derive(Clone, Copy, PartialEq)]
enum Encoding {
    Ascii,
    Little,
    Big,
}

#[derive(Clone, Copy)]
enum Type {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

enum Property {
    Scalar(String, Type),
    /// The type of its count, then of its items.
    List(String, Type, Type),
}

struct Element {
    name: String,
    count: usize,
    properties: Vec<Property>,
}

impl Type {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "char" | "int8" => Type::I8,
            "uchar" | "uint8" => Type::U8,
            "short" | "int16" => Type::I16,
            "ushort" | "uint16" => Type::U16,
            "int" | "int32" => Type::I32,
            "uint" | "uint32" => Type::U32,
            "float" | "float32" => Type::F32,
            "double" | "float64" => Type::F64,
            _ => return None,
        })
    }

    fn size(self) -> usize {
        match self {
            Type::I8 | Type::U8 => 1,
            Type::I16 | Type::U16 => 2,
            Type::I32 | Type::U32 | Type::F32 => 4,
            Type::F64 => 8,
        }
    }
}

pub fn parse(bytes: &[u8]) -> Result<Triangles, Error> {
    const END: &[u8] = b"end_header";
    let end = bytes
        .windows(END.len())
        .position(|w| w == END)
        .ok_or_else(|| format_error("no end_header"))?;
    let body_start = bytes[end..]
        .iter()
        .position(|&b| b == b'\n')
        .map(|i| end + i + 1)
        .ok_or_else(|| format_error("nothing after end_header"))?;
    let header = std::str::from_utf8(&bytes[..end]).map_err(|_| format_error("the header is not text"))?;
    let (encoding, elements) = header_of(header)?;
    let mut values = Values {
        encoding,
        bytes: &bytes[body_start..],
        at: 0,
    };

    let mut mesh = Triangles::default();
    let mut corners = Vec::new();
    for element in &elements {
        for _ in 0..element.count {
            let mut point = [0.0; 3];
            for property in &element.properties {
                match property {
                    Property::Scalar(name, t) => {
                        let value = values.next(*t)?;
                        if let Some(axis) = ["x", "y", "z"].iter().position(|n| n == name) {
                            point[axis] = value;
                        }
                    }
                    Property::List(name, count, item) => {
                        let count = values.next(*count)? as usize;
                        let indices = element.name == "face" && (name == "vertex_indices" || name == "vertex_index");
                        corners.clear();
                        for _ in 0..count {
                            corners.push(values.next(*item)?);
                        }
                        if indices {
                            add_face(&mut mesh, &corners, &elements)?;
                        }
                    }
                }
            }
            if element.name == "vertex" {
                mesh.points.push(Vec3::new(point[0], point[1], point[2]));
            }
        }
    }
    Ok(mesh)
}

fn add_face(mesh: &mut Triangles, corners: &[f64], elements: &[Element]) -> Result<(), Error> {
    let points = elements.iter().find(|e| e.name == "vertex").map_or(0, |e| e.count);
    let corners: Vec<u32> = corners
        .iter()
        .map(|&i| (i >= 0.0 && (i as usize) < points).then_some(i as u32))
        .collect::<Option<_>>()
        .ok_or_else(|| format_error("a face names a point the file does not have"))?;
    if corners.len() < 3 {
        return Err(format_error("a face of fewer than 3 points"));
    }
    mesh.polygon(&corners);
    Ok(())
}

fn header_of(header: &str) -> Result<(Encoding, Vec<Element>), Error> {
    let mut lines = header.lines();
    if lines.next().map(str::trim) != Some("ply") {
        return Err(format_error("not a PLY file"));
    }
    let mut encoding = None;
    let mut elements: Vec<Element> = Vec::new();
    for line in lines {
        let tokens: Vec<&str> = line.split_ascii_whitespace().collect();
        let broken = || format_error(format_args!("header line \"{line}\""));
        match tokens[..] {
            ["format", name, _] => {
                encoding = Some(match name {
                    "ascii" => Encoding::Ascii,
                    "binary_little_endian" => Encoding::Little,
                    "binary_big_endian" => Encoding::Big,
                    _ => return Err(broken()),
                })
            }
            ["element", name, count] => elements.push(Element {
                name: name.to_string(),
                count: count.parse().map_err(|_| broken())?,
                properties: Vec::new(),
            }),
            ["property", "list", count, item, name] => {
                let (count, item) = (Type::parse(count).ok_or_else(broken)?, Type::parse(item).ok_or_else(broken)?);
                let element = elements.last_mut().ok_or_else(broken)?;
                element.properties.push(Property::List(name.to_string(), count, item));
            }
            ["property", t, name] => {
                let t = Type::parse(t).ok_or_else(broken)?;
                let element = elements.last_mut().ok_or_else(broken)?;
                element.properties.push(Property::Scalar(name.to_string(), t));
            }
            _ => {}
        }
    }
    Ok((encoding.ok_or_else(|| format_error("no format line"))?, elements))
}

/// The values after the header, one at a time.
struct Values<'a> {
    encoding: Encoding,
    bytes: &'a [u8],
    at: usize,
}

impl Values<'_> {
    fn next(&mut self, t: Type) -> Result<f64, Error> {
        if self.encoding == Encoding::Ascii {
            return self.next_text();
        }
        let size = t.size();
        let raw = self
            .bytes
            .get(self.at..self.at + size)
            .ok_or_else(|| format_error("the file ends early"))?;
        self.at += size;
        let mut word = [0; 8];
        word[..size].copy_from_slice(raw);
        if self.encoding == Encoding::Big {
            word[..size].reverse();
        }
        Ok(match t {
            Type::I8 => i8::from_le_bytes([word[0]]) as f64,
            Type::U8 => word[0] as f64,
            Type::I16 => i16::from_le_bytes([word[0], word[1]]) as f64,
            Type::U16 => u16::from_le_bytes([word[0], word[1]]) as f64,
            Type::I32 => i32::from_le_bytes(word[..4].try_into().unwrap()) as f64,
            Type::U32 => u32::from_le_bytes(word[..4].try_into().unwrap()) as f64,
            Type::F32 => f32::from_le_bytes(word[..4].try_into().unwrap()) as f64,
            Type::F64 => f64::from_le_bytes(word),
        })
    }

    fn next_text(&mut self) -> Result<f64, Error> {
        let rest = &self.bytes[self.at..];
        let start = rest
            .iter()
            .position(|b| !b.is_ascii_whitespace())
            .ok_or_else(|| format_error("the file ends early"))?;
        let len = rest[start..].iter().position(u8::is_ascii_whitespace).unwrap_or(rest.len() - start);
        self.at += start + len;
        std::str::from_utf8(&rest[start..start + len])
            .ok()
            .and_then(|t| t.parse().ok())
            .ok_or_else(|| format_error("a number expected"))
    }
}

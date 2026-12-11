//! Files the program reads and writes. Meshes come in as STL (binary and
//! ASCII), OBJ and PLY: points and triangles, polygons split into fans,
//! everything else in the files ignored. Lengths are taken as millimetres.

mod obj;
mod ply;
pub mod project;
mod stl;

pub use stl::write as write_stl;

use std::fmt;
use std::path::Path;

use crate::math::Vec3;

/// Triangles over points, as a file holds them: not yet welded or checked.
#[derive(Debug, Default, PartialEq)]
pub struct Triangles {
    pub points: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
}

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// The file's extension is none of the formats.
    Unknown,
    /// The file breaks its format, at the given place.
    Format(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Unknown => write!(f, "not an STL, OBJ or PLY file"),
            Error::Format(at) => write!(f, "broken file: {at}"),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// The formats meshes are read from, by file extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Stl,
    Obj,
    Ply,
}

/// The extensions of the formats, in lower case, in the order of `FORMATS`.
pub const EXTENSIONS: [&str; 3] = ["stl", "obj", "ply"];
const FORMATS: [Format; 3] = [Format::Stl, Format::Obj, Format::Ply];

impl Format {
    pub fn of(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        let i = EXTENSIONS.iter().position(|&e| e == extension)?;
        Some(FORMATS[i])
    }
}

/// Reads the mesh in the file at `path`.
pub fn read_mesh(path: &Path) -> Result<Triangles, Error> {
    let format = Format::of(path).ok_or(Error::Unknown)?;
    parse(format, &std::fs::read(path)?)
}

pub fn parse(format: Format, bytes: &[u8]) -> Result<Triangles, Error> {
    match format {
        Format::Stl => stl::parse(bytes),
        Format::Obj => obj::parse(bytes),
        Format::Ply => ply::parse(bytes),
    }
}

impl Triangles {
    /// Adds a polygon over points already added, as a fan from its first.
    fn polygon(&mut self, corners: &[u32]) {
        for pair in corners[1..].windows(2) {
            self.triangles.push([corners[0], pair[0], pair[1]]);
        }
    }
}

fn format_error(at: impl fmt::Display) -> Error {
    Error::Format(at.to_string())
}

/// Text tokens separated by whitespace, with the line each came from.
fn text(bytes: &[u8]) -> Result<&str, Error> {
    std::str::from_utf8(bytes).map_err(|e| format_error(format_args!("not text at byte {}", e.valid_up_to())))
}

fn number(token: Option<&str>, line: usize) -> Result<f64, Error> {
    token
        .and_then(|t| t.parse().ok())
        .ok_or_else(|| format_error(format_args!("line {line}: a number expected")))
}

use std::f64::consts::PI;

use crate::io::{Error, Format, Triangles, parse, write_stl};
use crate::kernel::import::import;
use crate::math::Vec3;
use crate::tests::boolean::volume;

/// A cube of edge 2 from the origin: its corners (bits x, y, z) and its
/// sides as quads, counter-clockwise from outside.
const QUADS: [[u32; 4]; 6] = [
    [1, 3, 7, 5],
    [0, 4, 6, 2],
    [2, 6, 7, 3],
    [0, 1, 5, 4],
    [4, 5, 7, 6],
    [0, 2, 3, 1],
];

fn corner(i: u32) -> Vec3 {
    Vec3::new((i & 1) as f64, (i >> 1 & 1) as f64, (i >> 2 & 1) as f64) * 2.0
}

fn triangles() -> impl Iterator<Item = [u32; 3]> {
    QUADS.into_iter().flat_map(|[a, b, c, d]| [[a, b, c], [a, c, d]])
}

/// The cube imported: welded into 8 points, closed, of volume 8.
fn assert_cube(mesh: &Triangles) {
    let (mesh, report) = import(&mesh.points, &mesh.triangles, PI / 6.0);
    assert!(report.solid(), "{report:?}");
    assert_eq!(report.flipped, 0);
    assert_eq!((mesh.points.len(), mesh.faces.len()), (8, 6));
    assert!((volume(&mesh) - 8.0).abs() < 1e-12);
}

fn binary_stl(header: &[u8]) -> Vec<u8> {
    let mut bytes = header.to_vec();
    bytes.resize(80, b' ');
    bytes.extend(12u32.to_le_bytes());
    for t in triangles() {
        bytes.extend([0.0f32; 3].iter().flat_map(|x| x.to_le_bytes()));
        for p in t.map(corner) {
            bytes.extend(p.to_f32().iter().flat_map(|x| x.to_le_bytes()));
        }
        bytes.extend([0, 0]);
    }
    bytes
}

#[test]
fn binary_stl_even_with_a_solid_header() {
    for header in [&b"exported"[..], b"solid cube"] {
        let mesh = parse(Format::Stl, &binary_stl(header)).unwrap();
        assert_eq!((mesh.points.len(), mesh.triangles.len()), (36, 12));
        assert_cube(&mesh);
    }
}

#[test]
fn ascii_stl() {
    let mut text = String::from("solid cube\n");
    for t in triangles() {
        text += "  facet normal 0 0 0\n    outer loop\n";
        for p in t.map(corner) {
            text += &format!("      vertex {} {} {:e}\n", p.x, p.y, p.z);
        }
        text += "    endloop\n  endfacet\n";
    }
    text += "endsolid cube\n";
    assert_cube(&parse(Format::Stl, text.as_bytes()).unwrap());
    let broken = "solid x\nfacet\nouter loop\nvertex 1 2\nendloop\n";
    assert!(matches!(parse(Format::Stl, broken.as_bytes()), Err(Error::Format(_))));
}

#[test]
fn obj_quads_with_texture_and_negative_indices() {
    let mut text = String::from("# a cube\no cube\n");
    for i in 0..8 {
        let p = corner(i);
        text += &format!("v {} {} {}\nvt 0 0\n", p.x, p.y, p.z);
    }
    for (n, quad) in QUADS.iter().enumerate() {
        let index = |p: u32| match n % 2 {
            0 => format!("{}/1/1", p + 1),
            _ => format!("{}", p as i64 - 8),
        };
        text += &format!("f {}\n", quad.map(index).join(" "));
    }
    let mesh = parse(Format::Obj, text.as_bytes()).unwrap();
    assert_eq!(mesh.triangles.len(), 12);
    assert_cube(&mesh);
    assert!(parse(Format::Obj, b"v 0 0 0\nf 1 2 3\n").is_err());
}

fn ply_header(format: &str) -> String {
    format!(
        "ply\nformat {format} 1.0\ncomment made by hand\nelement vertex 8\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nelement face 6\nproperty list uchar int vertex_indices\nproperty int flags\nend_header\n"
    )
}

#[test]
fn ply_in_text_and_both_byte_orders() {
    let mut text = ply_header("ascii");
    for i in 0..8 {
        let p = corner(i);
        text += &format!("{} {} {} 255\n", p.x, p.y, p.z);
    }
    for quad in QUADS {
        text += &format!("4 {} {} {} {} 7\n", quad[0], quad[1], quad[2], quad[3]);
    }
    assert_cube(&parse(Format::Ply, text.as_bytes()).unwrap());

    for (format, big) in [("binary_little_endian", false), ("binary_big_endian", true)] {
        let mut bytes = ply_header(format).into_bytes();
        let word = |bytes: &mut Vec<u8>, mut b: Vec<u8>| {
            if big {
                b.reverse();
            }
            bytes.extend(b);
        };
        for i in 0..8 {
            for x in corner(i).to_f32() {
                word(&mut bytes, x.to_le_bytes().to_vec());
            }
            bytes.push(255);
        }
        for quad in QUADS {
            bytes.push(4);
            for p in quad {
                word(&mut bytes, (p as i32).to_le_bytes().to_vec());
            }
            word(&mut bytes, 7i32.to_le_bytes().to_vec());
        }
        assert_cube(&parse(Format::Ply, &bytes).unwrap());
    }
}

#[test]
fn formats_go_by_extension() {
    use std::path::Path;
    assert_eq!(Format::of(Path::new("a/Part.STL")), Some(Format::Stl));
    assert_eq!(Format::of(Path::new("part.obj")), Some(Format::Obj));
    assert_eq!(Format::of(Path::new("part.ply")), Some(Format::Ply));
    assert_eq!(Format::of(Path::new("part.step")), None);
}

/// A written binary STL reads back as the triangles, normals and all.
#[test]
fn binary_stl_round_trips() {
    let triangles = [
        [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 2.0, 0.0)],
        [Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 3.0), Vec3::new(1.0, 0.0, 0.0)],
    ];
    let bytes = write_stl(triangles.into_iter());
    assert_eq!(bytes.len(), 84 + 2 * 50);
    let normal = |t: usize| -> [f32; 3] { std::array::from_fn(|k| f32::from_le_bytes(bytes[84 + 50 * t + 4 * k..][..4].try_into().unwrap())) };
    assert_eq!([normal(0), normal(1)], [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0]]);
    let file = parse(Format::Stl, &bytes).unwrap();
    let read: Vec<[Vec3; 3]> = file.triangles.iter().map(|t| t.map(|p| file.points[p as usize])).collect();
    assert_eq!(read, triangles);
}

/// The budget's case: a binary STL of about a million triangles, parsed
/// and imported.
#[test]
fn a_million_triangles_timing() {
    use crate::kernel::Shape;
    let sphere = Shape::Sphere { radius: 20.0 }.mesh(2e-4);
    let bytes = write_stl((0..sphere.triangles.len() as u32).map(|t| sphere.corners(t)));
    let start = std::time::Instant::now();
    let file = parse(Format::Stl, &bytes).unwrap();
    let parsed = start.elapsed();
    let (mesh, report) = import(&file.points, &file.triangles, PI / 6.0);
    let imported = start.elapsed() - parsed;
    eprintln!(
        "{} triangles: parsed in {:.0} ms, imported in {:.0} ms; {} faces, {report:?}",
        mesh.triangles.len(),
        parsed.as_secs_f64() * 1000.0,
        imported.as_secs_f64() * 1000.0,
        mesh.faces.len(),
    );
    assert!(report.solid());
}

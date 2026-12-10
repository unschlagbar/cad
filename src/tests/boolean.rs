use std::collections::HashMap;
use std::f64::consts::TAU;

use super::Random;
use crate::kernel::boolean::{Csg, Error, Op, Operand, boolean, evaluate};
use crate::kernel::bvh::{Aabb, Bvh};
use crate::kernel::intersect::intersect;
use crate::kernel::mesh_index::MeshIndex;
use crate::kernel::{Face, Mesh, Shape, Surface, Triangle};
use crate::math::{Quat, Transform, Vec3};

/// A mesh moved and turned, surfaces with it.
fn place(mesh: &Mesh, transform: Transform) -> Mesh {
    let m = transform.matrix();
    let turn = |v: Vec3| m.transform_vector(v);
    let points = mesh.points.iter().map(|&p| m.transform_point(p)).collect();
    let faces = mesh
        .faces
        .iter()
        .map(|f| Face {
            surface: match f.surface {
                Surface::Plane { origin, normal } => Surface::Plane {
                    origin: m.transform_point(origin),
                    normal: turn(normal),
                },
                Surface::Cylinder { origin, axis } => Surface::Cylinder {
                    origin: m.transform_point(origin),
                    axis: turn(axis),
                },
                Surface::Sphere { center } => Surface::Sphere {
                    center: m.transform_point(center),
                },
            },
        })
        .collect();
    Mesh::new(points, mesh.triangles.clone(), faces)
}

fn at(shape: Shape, x: f64, y: f64, z: f64) -> Mesh {
    place(&shape.mesh(), Transform::at(Vec3::new(x, y, z)))
}

fn cube(edge: f64) -> Shape {
    Shape::Box { size: Vec3::ONE * edge }
}

fn volume(mesh: &Mesh) -> f64 {
    mesh.triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.points.map(|i| mesh.points[i as usize]);
            a.dot(b.cross(c)) / 6.0
        })
        .sum()
}

/// Closed: every directed edge is matched by as many in the other direction
/// (more than one pair where solids only touch along an edge).
fn assert_closed(mesh: &Mesh) {
    let mut count: HashMap<(u32, u32), i32> = HashMap::new();
    for t in &mesh.triangles {
        let [a, b, c] = t.points;
        for (p, q) in [(a, b), (b, c), (c, a)] {
            assert_ne!(p, q, "a degenerate triangle");
            *count.entry((p, q)).or_default() += 1;
            *count.entry((q, p)).or_default() -= 1;
        }
    }
    assert!(count.values().all(|&n| n == 0), "the mesh is not closed");
}

/// No two triangles that share no point meet, except where rounding the
/// result's points to f64 made them: one is a needle thinner than the
/// rounding, tipped through a neighbour, or one reaches through the other
/// by less than the rounding (pieces that lie within it of each other).
/// Returns how many did.
fn assert_no_self_intersection(mesh: &Mesh) -> usize {
    let corners = |t: &Triangle| t.points.map(|i| mesh.points[i as usize]);
    let size = |c: [Vec3; 3]| c.iter().map(|p| p.length()).fold(1.0, f64::max);
    let thin = |c: [Vec3; 3]| {
        let longest = [c[1] - c[0], c[2] - c[1], c[0] - c[2]].iter().map(|e| e.length()).fold(0.0, f64::max);
        let height = (c[1] - c[0]).cross(c[2] - c[0]).length() / longest;
        height < 1e-12 * size(c)
    };
    // How far `c` reaches through the plane of `d`, on its shorter side.
    let depth = |c: [Vec3; 3], d: [Vec3; 3]| {
        let normal = (d[1] - d[0]).cross(d[2] - d[0]).normalize();
        let distances = c.map(|p| (p - d[0]).dot(normal));
        let (below, above) = distances.iter().fold((0.0, 0.0), |(lo, hi): (f64, f64), &x| (lo.min(x), hi.max(x)));
        (-below).min(above)
    };
    let boxes: Vec<Aabb> = mesh.triangles.iter().map(|t| Aabb::around(corners(t))).collect();
    let tree = Bvh::new(&boxes);
    let mut tipped = 0;
    tree.for_overlapping_pairs(&tree, |i, j| {
        let (s, t) = (&mesh.triangles[i as usize], &mesh.triangles[j as usize]);
        let (c, d) = (corners(s), corners(t));
        if i < j && !s.points.iter().any(|p| t.points.contains(p)) && intersect(&c, &d).is_some() {
            let shallow = depth(c, d).min(depth(d, c)) < 1e-12 * size(c).max(size(d));
            assert!(thin(c) || thin(d) || shallow, "triangles {i} and {j} meet");
            tipped += 1;
        }
    });
    tipped
}

/// Every triangle of a planar face lies in the face's plane: the face can
/// carry a sketch.
fn assert_planes_kept(mesh: &Mesh) {
    for t in &mesh.triangles {
        if let Surface::Plane { origin, normal } = mesh.faces[t.face as usize].surface {
            for i in t.points {
                let d = (mesh.points[i as usize] - origin).dot(normal);
                assert!(d.abs() < 1e-9, "a point {d} off its face's plane");
            }
        }
    }
}

/// `evaluate`, with the meshes' indices built here.
fn evaluate_meshes(meshes: &[&Mesh], csg: &Csg) -> Result<Mesh, Error> {
    let indices: Vec<MeshIndex> = meshes.iter().map(|mesh| MeshIndex::new(mesh)).collect();
    let operands: Vec<Operand> = meshes.iter().zip(&indices).map(|(&mesh, index)| Operand { mesh, index }).collect();
    evaluate(&operands, csg)
}

/// `boolean`, with the meshes' indices built here.
fn boolean_meshes(a: &Mesh, b: &Mesh, op: Op) -> Result<Mesh, Error> {
    let (ia, ib) = (MeshIndex::new(a), MeshIndex::new(b));
    boolean(Operand { mesh: a, index: &ia }, Operand { mesh: b, index: &ib }, op)
}

fn run(a: &Mesh, b: &Mesh, op: Op) -> Mesh {
    let result = boolean_meshes(a, b, op).expect("a classified result");
    assert_closed(&result);
    assert_no_self_intersection(&result);
    assert_planes_kept(&result);
    assert_eq!(result.faces.len(), a.faces.len() + b.faces.len());
    result
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9 * (1.0 + a.abs().max(b.abs()))
}

#[test]
fn overlapping_boxes() {
    let a = at(cube(2.0), 0.0, 0.0, 0.0);
    let b = at(cube(2.0), 1.0, 0.5, 0.25);
    let common = 1.0 * 1.5 * 1.75;
    assert!(close(volume(&run(&a, &b, Op::Union)), 16.0 - common));
    assert!(close(volume(&run(&a, &b, Op::Intersection)), common));
    assert!(close(volume(&run(&a, &b, Op::Difference)), 8.0 - common));
    assert!(close(volume(&run(&b, &a, Op::Difference)), 8.0 - common));
}

#[test]
fn hole_through_a_box() {
    let block = at(cube(2.0), 0.0, 0.0, 0.0);
    let (radius, n) = (0.5, 32.0);
    let pin = at(Shape::Cylinder { radius, height: 4.0 }, 0.1, 0.2, 0.0);
    let hole = run(&block, &pin, Op::Difference);
    let polygon = n / 2.0 * radius * radius * (TAU / n).sin();
    assert!(close(volume(&hole), 8.0 - 2.0 * polygon));
    // The hole's wall is the cylinder's side, a face of the second operand.
    let side = block.faces.len() as u32;
    assert!(hole.triangles.iter().any(|t| t.face == side));
}

/// Faces in one plane, edges on edges, a single shared corner.
#[test]
fn touching_boxes() {
    let a = at(cube(2.0), 0.0, 0.0, 0.0);
    for (offset, shared) in [((2.0, 0.0, 0.0), "a face"), ((2.0, 2.0, 0.0), "an edge"), ((2.0, 2.0, 2.0), "a corner")] {
        let b = at(cube(2.0), offset.0, offset.1, offset.2);
        assert!(close(volume(&run(&a, &b, Op::Union)), 16.0), "touching at {shared}");
        assert!(close(volume(&run(&a, &b, Op::Intersection)), 0.0), "touching at {shared}");
        assert!(close(volume(&run(&a, &b, Op::Difference)), 8.0), "touching at {shared}");
    }
    // Sharing part of a face.
    let b = at(cube(2.0), 2.0, 1.0, 0.5);
    assert!(close(volume(&run(&a, &b, Op::Union)), 16.0));
    // Flush: one face in the plane of the other's, inside it.
    let flush = at(cube(1.0), 0.0, 0.0, 0.5);
    assert!(close(volume(&run(&a, &flush, Op::Difference)), 7.0));
    assert!(close(volume(&run(&a, &flush, Op::Union)), 8.0));
}

#[test]
fn identical_and_nested_bodies() {
    let a = at(cube(2.0), 0.0, 0.0, 0.0);
    assert!(close(volume(&run(&a, &a, Op::Union)), 8.0));
    assert!(close(volume(&run(&a, &a, Op::Intersection)), 8.0));
    assert_eq!(run(&a, &a, Op::Difference).triangles.len(), 0);

    let inner = at(cube(1.0), 0.1, 0.0, -0.2);
    assert!(close(volume(&run(&a, &inner, Op::Union)), 8.0));
    assert!(close(volume(&run(&a, &inner, Op::Intersection)), 1.0));
    assert!(close(volume(&run(&a, &inner, Op::Difference)), 7.0));
    assert_eq!(run(&inner, &a, Op::Difference).triangles.len(), 0);

    let apart = at(cube(1.0), 5.0, 0.0, 0.0);
    assert!(close(volume(&run(&a, &apart, Op::Union)), 9.0));
    assert_eq!(run(&a, &apart, Op::Intersection).triangles.len(), 0);
}

/// A pin of the hole's own diameter, with the same subdivision: its side
/// lies exactly on the hole's wall. One expression over the three operands.
#[test]
fn pin_in_a_hole_of_its_size() {
    let block = at(cube(2.0), 0.0, 0.0, 0.0);
    let long = at(Shape::Cylinder { radius: 0.5, height: 4.0 }, 0.0, 0.0, 0.0);
    let short = at(Shape::Cylinder { radius: 0.5, height: 2.0 }, 0.0, 0.0, 0.0);
    let [b, l, s] = [0, 1, 2].map(Csg::Operand);
    let filled = check(evaluate_meshes(&[&block, &long, &short], &Csg::union(Csg::difference(b, l), s)).unwrap());
    assert!(close(volume(&filled), 8.0));
    // Half way in: the hole's open part stays.
    let half = at(Shape::Cylinder { radius: 0.5, height: 1.0 }, 0.0, 0.0, -0.5);
    let [b, l, s] = [0, 1, 2].map(Csg::Operand);
    let partly = check(evaluate_meshes(&[&block, &long, &half], &Csg::union(Csg::difference(b, l), s)).unwrap());
    let polygon = 16.0 * 0.25 * (TAU / 32.0).sin();
    assert!(close(volume(&partly), 8.0 - polygon));
}

/// Three bodies at once: curves of two of them cross on the third. The
/// volumes follow inclusion and exclusion.
#[test]
fn three_bodies_in_one_expression() {
    let mut random = Random(41);
    let mut tipped = 0;
    for round in 0..60 {
        let meshes: Vec<Mesh> = (0..3).map(|_| random_body(&mut random)).collect();
        let refs: Vec<&Mesh> = meshes.iter().collect();
        let [a, b, c] = [0, 1, 2].map(Csg::Operand);
        let measure = |csg: Csg, tipped: &mut usize| {
            let result = boolean_checked(&refs, &csg, tipped);
            volume(&result)
        };
        let all = measure(Csg::union(Csg::union(a.clone(), b.clone()), c.clone()), &mut tipped);
        let ab = measure(Csg::intersection(a.clone(), b.clone()), &mut tipped);
        let bc = measure(Csg::intersection(b.clone(), c.clone()), &mut tipped);
        let ca = measure(Csg::intersection(c.clone(), a.clone()), &mut tipped);
        let abc = measure(Csg::intersection(Csg::intersection(a, b), c), &mut tipped);
        let sum: f64 = meshes.iter().map(volume).sum();
        assert!((all - (sum - ab - bc - ca + abc)).abs() < 1e-9, "round {round}");
    }
    eprintln!("three bodies: {tipped} pairs tipped by rounding");
}

fn boolean_checked(meshes: &[&Mesh], csg: &Csg, tipped: &mut usize) -> Mesh {
    let result = evaluate_meshes(meshes, csg).expect("a classified result");
    assert_closed(&result);
    *tipped += assert_no_self_intersection(&result);
    assert_planes_kept(&result);
    result
}

fn check(result: Mesh) -> Mesh {
    assert_closed(&result);
    assert_no_self_intersection(&result);
    assert_planes_kept(&result);
    result
}

fn random_body(random: &mut Random) -> Mesh {
    let shapes = [
        Shape::Box { size: Vec3::new(2.0, 1.5, 1.0) },
        Shape::Cylinder { radius: 0.7, height: 1.8 },
        Shape::Sphere { radius: 0.9 },
    ];
    let shape = shapes[(random.next(1.5) + 1.5) as usize % 3];
    let rotation = Quat::from_axis_angle(random.point(1.0).normalize(), random.next(3.0));
    let transform = Transform {
        translation: random.point(0.8),
        rotation,
        scale: Vec3::ONE,
    };
    place(&shape.mesh(), transform)
}

/// Over random placements of boxes, cylinders and spheres: the volume of A
/// plus B is that of their union plus their intersection, and A minus B
/// leaves A without the intersection.
#[test]
fn random_bodies_keep_volumes() {
    let mut random = Random(40);
    for round in 0..1000 {
        let (a, b) = (random_body(&mut random), random_body(&mut random));
        let (va, vb) = (volume(&a), volume(&b));
        let union = volume(&run(&a, &b, Op::Union));
        let common = volume(&run(&a, &b, Op::Intersection));
        let difference = volume(&run(&a, &b, Op::Difference));
        assert!((va + vb - union - common).abs() < 1e-9, "round {round}");
        assert!((va - common - difference).abs() < 1e-9, "round {round}");
    }
}

#[test]
fn results_are_deterministic() {
    let a = at(Shape::Sphere { radius: 1.0 }, 0.0, 0.0, 0.0);
    let b = place(
        &Shape::Cylinder { radius: 0.4, height: 3.0 }.mesh(),
        Transform {
            translation: Vec3::new(0.3, 0.1, 0.0),
            rotation: Quat::from_axis_angle(Vec3::X, 0.7),
            scale: Vec3::ONE,
        },
    );
    let first = run(&a, &b, Op::Difference);
    let second = run(&a, &b, Op::Difference);
    assert_eq!(first.points, second.points);
    let ids = |m: &Mesh| m.triangles.iter().map(|t| (t.points, t.face)).collect::<Vec<_>>();
    assert_eq!(ids(&first), ids(&second));
}

/// A UV sphere of about `2 * segments^2 / 2` triangles.
fn fine_sphere(radius: f64, segments: u32) -> Mesh {
    let rings = segments / 2;
    let mut points = vec![Vec3::new(0.0, 0.0, -radius), Vec3::new(0.0, 0.0, radius)];
    for ring in 1..rings {
        let (sin_p, cos_p) = (TAU / 2.0 * ring as f64 / rings as f64).sin_cos();
        for s in 0..segments {
            let (sin_a, cos_a) = (TAU * s as f64 / segments as f64).sin_cos();
            points.push(Vec3::new(radius * sin_p * cos_a, radius * sin_p * sin_a, -radius * cos_p));
        }
    }
    let at = |ring: u32, s: u32| 2 + (ring - 1) * segments + s % segments;
    let mut triangles = Vec::new();
    let t = |points| Triangle { points, face: 0 };
    for s in 0..segments {
        triangles.push(t([0, at(1, s + 1), at(1, s)]));
        triangles.push(t([1, at(rings - 1, s), at(rings - 1, s + 1)]));
        for ring in 1..rings - 1 {
            let [a, b, c, d] = [at(ring, s), at(ring, s + 1), at(ring + 1, s + 1), at(ring + 1, s)];
            triangles.push(t([a, b, c]));
            triangles.push(t([a, c, d]));
        }
    }
    let faces = vec![Face {
        surface: Surface::Sphere { center: Vec3::ZERO },
    }];
    Mesh::new(points, triangles, faces)
}

/// The budget's case: a hole drilled into a mesh of 100,000 triangles.
#[test]
fn hole_in_a_fine_mesh_timing() {
    let target = fine_sphere(20.0, 316);
    let drill = at(Shape::Cylinder { radius: 2.5, height: 60.0 }, 3.0, 1.0, 0.0);
    let start = std::time::Instant::now();
    let index = MeshIndex::new(&target);
    let indexed = start.elapsed();
    let start = std::time::Instant::now();
    let drill_index = MeshIndex::new(&drill);
    let result = boolean(
        Operand { mesh: &target, index: &index },
        Operand { mesh: &drill, index: &drill_index },
        Op::Difference,
    )
    .unwrap();
    let elapsed = start.elapsed();
    eprintln!(
        "hole in {} triangles: {:.1} ms, with the target's index built before in {:.1} ms; {} triangles out",
        target.triangles.len(),
        elapsed.as_secs_f64() * 1000.0,
        indexed.as_secs_f64() * 1000.0,
        result.triangles.len()
    );
    assert_closed(&result);
}

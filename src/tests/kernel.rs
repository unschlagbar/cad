use std::collections::HashSet;
use std::f64::consts::PI;

use crate::kernel::{DEFAULT_TOLERANCE, Element, Face, Mesh, Shape, Surface, Triangle};
use crate::math::{Quat, Transform, Vec3};

fn shapes() -> [Shape; 3] {
    [
        Shape::Box {
            size: Vec3::new(2.0, 3.0, 4.0),
        },
        Shape::Cylinder {
            radius: 1.5,
            height: 2.0,
        },
        Shape::Sphere { radius: 2.0 },
    ]
}

/// Every side is used once in each direction, so the mesh is closed and
/// consistently oriented.
#[test]
fn primitives_are_closed() {
    for shape in shapes() {
        let mesh = shape.mesh(DEFAULT_TOLERANCE);
        let mut sides = HashSet::new();
        for triangle in &mesh.triangles {
            let [a, b, c] = triangle.points;
            for side in [(a, b), (b, c), (c, a)] {
                assert!(sides.insert(side), "{shape:?}: side {side:?} twice");
            }
        }
        for &(p, q) in &sides {
            assert!(sides.contains(&(q, p)), "{shape:?}: side {p}-{q} open");
        }
    }
}

#[test]
fn primitives_face_outward() {
    for shape in shapes() {
        let mesh = shape.mesh(DEFAULT_TOLERANCE);
        let mut volume = 0.0;
        for (i, triangle) in mesh.triangles.iter().enumerate() {
            let [a, b, c] = mesh.corners(i as u32);
            let normal = (b - a).cross(c - a);
            let center = (a + b + c) * (1.0 / 3.0);
            let surface = mesh.faces[triangle.face as usize].surface;
            assert!(
                normal.dot(surface.normal_at(center).unwrap()) > 0.0,
                "{shape:?}: triangle {i}"
            );
            volume += a.dot(b.cross(c)) / 6.0;
        }
        let exact = match shape {
            Shape::Box { size } => size.x * size.y * size.z,
            Shape::Cylinder { radius, height } => PI * radius * radius * height,
            Shape::Sphere { radius } => 4.0 / 3.0 * PI * radius.powi(3),
        };
        assert!(
            (volume / exact - 1.0).abs() < 0.05,
            "{shape:?}: volume {volume}"
        );
    }
}

#[test]
fn primitives_have_their_faces_edges_and_vertices() {
    let counts: Vec<_> = shapes()
        .iter()
        .map(|shape| {
            let mesh = shape.mesh(DEFAULT_TOLERANCE);
            (mesh.faces.len(), mesh.edges.len(), mesh.vertices.len())
        })
        .collect();
    assert_eq!(counts, [(6, 12, 8), (3, 2, 0), (1, 0, 0)]);
}

#[test]
fn box_edges_run_between_two_corners() {
    let mesh = shapes()[0].mesh(DEFAULT_TOLERANCE);
    let corners: HashSet<u32> = mesh.vertices.iter().map(|v| v.point).collect();
    for edge in &mesh.edges {
        assert!(!edge.closed);
        assert_eq!(edge.points.len(), 2);
        assert!(edge.points.iter().all(|p| corners.contains(p)));
        assert_ne!(edge.faces[0], edge.faces[1]);
    }
}

#[test]
fn cylinder_edges_are_closed_circles_around_the_caps() {
    let mesh = shapes()[1].mesh(DEFAULT_TOLERANCE);
    let around = mesh.triangles.iter().filter(|t| t.face == 0).count() / 2;
    for edge in &mesh.edges {
        assert!(edge.closed);
        assert_eq!(edge.points.len(), around);
        let names = edge.faces.map(|f| shapes()[1].face_names()[f as usize]);
        assert_eq!(names[0], "cylinder side");
        let z = mesh.points[edge.points[0] as usize].z;
        assert!(edge.points.iter().all(|&p| mesh.points[p as usize].z == z));
    }
}

#[test]
fn shape_key_tells_parameters_apart() {
    let a = Shape::Sphere { radius: 1.0 };
    let b = Shape::Sphere { radius: 1.5 };
    let c = Shape::Cylinder {
        radius: 1.0,
        height: 0.0,
    };
    assert_eq!(a.key(), Shape::Sphere { radius: 1.0 }.key());
    assert_ne!(a.key(), b.key());
    assert_ne!(a.key(), c.key());
}

#[test]
fn every_face_has_a_name() {
    for shape in shapes() {
        assert_eq!(shape.mesh(DEFAULT_TOLERANCE).faces.len(), shape.face_names().len());
    }
}

#[test]
fn bounding_radius_holds_every_point() {
    for shape in shapes() {
        let radius = shape.bounding_radius();
        let far = shape
            .mesh(DEFAULT_TOLERANCE)
            .points
            .iter()
            .map(|p| p.length())
            .fold(0.0, f64::max);
        assert!(far <= radius + 1e-12 && far > radius * 0.99, "{shape:?}");
    }
}

#[test]
fn element_counts_match_the_mesh() {
    for shape in shapes() {
        let mesh = shape.mesh(DEFAULT_TOLERANCE);
        let counts = [mesh.faces.len(), mesh.edges.len(), mesh.vertices.len()].map(|n| n as u32);
        assert_eq!(shape.element_counts(), counts, "{shape:?}");
    }
    let small = Shape::Box {
        size: Vec3::new(1.0, 1.0, 1.0),
    };
    assert_eq!(small.element_counts(), [6, 12, 8]);
}

#[test]
fn element_points_lie_on_the_element() {
    let mesh = Shape::Box {
        size: Vec3::new(2.0, 2.0, 2.0),
    }
    .mesh(DEFAULT_TOLERANCE);
    let top = BOX_TOP;
    for p in mesh.element_points(Element::Face(top)) {
        assert_eq!(p.z, 1.0);
    }
    for (i, edge) in mesh.edges.iter().enumerate() {
        let points = mesh.element_points(Element::Edge(i as u32));
        assert_eq!(points.len(), edge.points.len());
    }
    assert_eq!(mesh.element_points(Element::Vertex(0)).len(), 1);
}

/// Index of the box's +Z face (`Shape::face_names`).
const BOX_TOP: u32 = 4;

#[test]
fn edge_chain_continues_through_two_edge_vertices() {
    // Face 0 above the x axis; faces 1 and 2 below it touch only at (1, 0),
    // so the edges 0|1 and 0|2 meet there and nothing else does.
    let p = |x, y| Vec3::new(x, y, 0.0);
    let points = vec![
        p(0.0, 0.0),
        p(1.0, 0.0),
        p(2.0, 0.0),
        p(2.0, 1.0),
        p(0.0, 1.0),
        p(0.5, -1.0),
        p(1.5, -1.0),
    ];
    let t = |points, face| Triangle { points, face };
    let triangles = vec![
        t([0, 1, 4], 0),
        t([1, 2, 3], 0),
        t([1, 3, 4], 0),
        t([0, 5, 1], 1),
        t([1, 6, 2], 2),
    ];
    let plane = Face {
        surface: Surface::Plane {
            origin: Vec3::ZERO,
            normal: Vec3::Z,
        },
    };
    let mesh = Mesh::new(points, triangles, vec![plane; 3]);
    assert_eq!(mesh.edges.len(), 2);
    assert_eq!(mesh.edge_chain(0), vec![0, 1]);
    assert_eq!(mesh.edge_chain(1), vec![1, 0]);

    // Box corners join three edges: a chain is one edge.
    let cube = shapes()[0].mesh(DEFAULT_TOLERANCE);
    assert_eq!(cube.edge_chain(3), vec![3]);
}

#[test]
fn dimensions_name_and_change_the_parameters() {
    let cylinder = Shape::Cylinder {
        radius: 1.0,
        height: 2.0,
    };
    assert_eq!(cylinder.dimension_names(), ["Radius", "Height"]);
    assert_eq!(
        cylinder.with_dimension(1, 5.0),
        Shape::Cylinder {
            radius: 1.0,
            height: 5.0
        }
    );
    let size = Vec3::new(1.0, 2.0, 3.0);
    assert_eq!(Shape::Box { size }.dimensions(), [1.0, 2.0, 3.0]);
}

/// A placed mesh's normals are those of its placed surfaces, even under a
/// scale that makes a sphere an ellipsoid and a cylinder elliptic: the
/// normal at a point is the placed local normal, through the inverse
/// transpose.
#[test]
fn placed_surfaces_keep_their_normals() {
    let transform = Transform {
        translation: Vec3::new(1.0, -2.0, 0.5),
        rotation: Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.8),
        scale: Vec3::new(2.0, 0.5, 1.5),
    };
    let matrix = transform.matrix();
    let [nx, ny, nz] = transform.normal_axes();
    let to_world = |n: Vec3| (nx * n.x + ny * n.y + nz * n.z).normalize();
    for shape in shapes() {
        let mesh = shape.mesh(DEFAULT_TOLERANCE);
        let placed = mesh.placed(&transform);
        for triangle in &mesh.triangles {
            let surface = mesh.faces[triangle.face as usize].surface;
            let moved = placed.faces[triangle.face as usize].surface;
            for p in triangle.points {
                let local = mesh.points[p as usize];
                let world = placed.points[p as usize];
                assert!((world - matrix.transform_point(local)).length() < 1e-12);
                let expected = to_world(surface.normal_at(local).unwrap());
                assert!((moved.normal_at(world).unwrap() - expected).length() < 1e-9);
            }
        }
    }
}

/// How far the mesh's triangles reach inside a surface at `distance`
/// `radius`, sampled on a grid over each triangle.
fn deepest(mesh: &Mesh, distance: impl Fn(Vec3) -> f64, radius: f64) -> f64 {
    const STEPS: u32 = 8;
    let mut deepest: f64 = 0.0;
    for triangle in &mesh.triangles {
        let [a, b, c] = triangle.points.map(|i| mesh.points[i as usize]);
        for i in 0..=STEPS {
            for j in 0..=STEPS - i {
                let (u, v) = (i as f64 / STEPS as f64, j as f64 / STEPS as f64);
                let p = a + (b - a) * u + (c - a) * v;
                deepest = deepest.max(radius - distance(p));
            }
        }
    }
    deepest
}

#[test]
fn curved_surfaces_stay_within_the_tolerance() {
    for radius in [0.05, 0.15, 1.0, 2.5, 20.0, 100.0] {
        for tolerance in [0.001, 0.01, 0.1] {
            let sphere = Shape::Sphere { radius }.mesh(tolerance);
            let depth = deepest(&sphere, Vec3::length, radius);
            assert!(depth <= tolerance * (1.0 + 1e-9), "sphere {radius} at {tolerance}: {depth}");

            let cylinder = Shape::Cylinder { radius, height: 1.0 }.mesh(tolerance);
            let side: Vec<_> = cylinder.triangles.iter().filter(|t| t.face == 0).copied().collect();
            let side = Mesh { triangles: side, ..cylinder };
            let off_axis = |p: Vec3| p.x.hypot(p.y);
            let depth = deepest(&side, off_axis, radius);
            assert!(depth <= tolerance * (1.0 + 1e-9), "cylinder {radius} at {tolerance}: {depth}");
        }
    }
}

#[test]
fn a_small_circle_still_gets_72_segments() {
    for radius in [0.01, 0.25, 5.0] {
        let cylinder = Shape::Cylinder { radius, height: 1.0 }.mesh(0.1);
        let side = cylinder.triangles.iter().filter(|t| t.face == 0).count();
        assert_eq!(side, 2 * 72, "cylinder {radius}");
    }
    let sphere = Shape::Sphere { radius: 0.25 }.mesh(0.1);
    let bottom = sphere.points.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
    let above = sphere.points.iter().filter(|p| p.z > bottom);
    let lowest_ring = above.map(|p| p.z).fold(f64::INFINITY, f64::min);
    assert_eq!(sphere.points.iter().filter(|p| p.z == lowest_ring).count(), 72);
}

#[test]
fn a_finer_tolerance_only_adds_triangles() {
    for shape in shapes() {
        let coarse = shape.mesh(0.1);
        let fine = shape.mesh(0.001);
        assert!(fine.triangles.len() >= coarse.triangles.len());
        let counts = |m: &Mesh| [m.faces.len(), m.edges.len(), m.vertices.len()];
        assert_eq!(counts(&fine), counts(&coarse), "{shape:?}");
        assert_eq!(counts(&fine).map(|n| n as u32), shape.element_counts());
    }
}

#[test]
fn equal_surfaces_get_equal_points() {
    // A pin and the cylinder of its hole: the same radius at another height.
    let pin = Shape::Cylinder { radius: 2.5, height: 10.0 }.mesh(DEFAULT_TOLERANCE);
    let hole = Shape::Cylinder { radius: 2.5, height: 30.0 }.mesh(DEFAULT_TOLERANCE);
    let ring = |m: &Mesh| -> Vec<[u64; 2]> {
        let bottom = m.points.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
        let points = m.points.iter().filter(|p| p.z == bottom && (p.x, p.y) != (0.0, 0.0));
        points.map(|p| [p.x.to_bits(), p.y.to_bits()]).collect()
    };
    assert_eq!(ring(&pin), ring(&hole));
}

#[test]
fn face_normal_of_a_freeform_face_is_its_nearest_triangle() {
    // A tetrahedron with one freeform face over all four triangles.
    let points = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z];
    let triangles = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]
        .map(|points| Triangle { points, face: 0 })
        .to_vec();
    let mesh = Mesh::new(points, triangles, vec![Face { surface: Surface::Freeform }]);
    let normal = |p| mesh.face_normal(0, p).unwrap();
    assert_eq!(normal(Vec3::new(0.2, 0.2, -0.1)), -Vec3::Z);
    assert_eq!(normal(Vec3::new(0.2, -0.1, 0.2)), -Vec3::Y);
    let slanted = Vec3::ONE.normalize();
    assert!((normal(Vec3::ONE * 0.4) - slanted).length() < 1e-12);

    let cube = Shape::Box { size: Vec3::ONE }.mesh(DEFAULT_TOLERANCE);
    let top = (0..cube.faces.len() as u32).find(|&f| cube.face_normal(f, Vec3::ZERO) == Some(Vec3::Z));
    assert!(top.is_some(), "a plane face answers with its plane's normal");
}

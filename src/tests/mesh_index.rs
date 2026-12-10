use crate::kernel::mesh_index::MeshIndex;
use crate::kernel::{DEFAULT_TOLERANCE, Face, Mesh, Shape, Surface, Triangle};
use crate::math::Vec3;

/// Each edge's neighbour runs the same two points the other way and names
/// the triangle back.
fn assert_neighbours(mesh: &Mesh) {
    let index = MeshIndex::new(mesh);
    for (t, triangle) in mesh.triangles.iter().enumerate() {
        let p = triangle.points;
        for e in 0..3 {
            let n = index.neighbours[t][e];
            let q = mesh.triangles[n as usize].points;
            let f = (0..3).find(|&f| q[f] == p[(e + 1) % 3] && q[(f + 1) % 3] == p[e]).expect("the edge the other way");
            assert_eq!(index.neighbours[n as usize][f], t as u32);
        }
    }
}

#[test]
fn neighbours_of_primitives() {
    for shape in [
        Shape::Box {
            size: Vec3::new(2.0, 3.0, 4.0),
        },
        Shape::Cylinder {
            radius: 1.5,
            height: 2.0,
        },
        Shape::Sphere { radius: 2.0 },
    ] {
        assert_neighbours(&shape.mesh(DEFAULT_TOLERANCE));
    }
}

/// Two tetrahedra sharing an edge: four triangles meet at it, and each
/// finds one running it the other way.
#[test]
fn neighbours_where_four_triangles_meet() {
    let points = vec![
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(-1.0, 0.0, 0.0),
        Vec3::new(0.0, -1.0, 0.0),
    ];
    let t = |points| Triangle { points, face: 0 };
    // Each tetrahedron: the shared edge 0-1 and two points of its own.
    let tetrahedron = |a: u32, b: u32| [t([0, b, a]), t([1, a, b]), t([0, a, 1]), t([0, 1, b])];
    let triangles = [tetrahedron(2, 3), tetrahedron(4, 5)].concat();
    let faces = vec![Face {
        surface: Surface::Sphere {
            center: Vec3::ZERO,
            normals: Surface::UNPLACED,
        },
    }];
    assert_neighbours(&Mesh::new(points, triangles, faces));
}

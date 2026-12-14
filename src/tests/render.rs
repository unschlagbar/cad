use pyronyx::vk::{Extent2D, Offset2D, Rect2D};

use crate::math::Vec3;
use crate::render::{OrbitCamera, ViewPreset};

fn viewport() -> Rect2D {
    Rect2D {
        offset: Offset2D { x: 300, y: 20 },
        extent: Extent2D {
            width: 1200,
            height: 800,
        },
    }
}

#[test]
fn unproject_inverts_project() {
    let camera = OrbitCamera::default();
    let viewport = viewport();
    let point = Vec3::new(0.4, -0.7, 0.9);
    let pixel = camera.project(viewport, point).unwrap();
    let [_, _, z, w] = (camera.projection(1.5) * camera.view()).transform(point);
    let back = camera
        .unproject(viewport, [pixel.x as f64, pixel.y as f64], z / w)
        .unwrap();
    // The pixel went through f32.
    assert!((back - point).length() < 1e-4, "{back:?}");
    assert!(camera.unproject(viewport, [700.0, 400.0], 0.0).is_none());
}

#[test]
fn region_projection_centres_the_region() {
    use crate::render::pick::region_projection;
    let camera = OrbitCamera::default();
    let viewport = viewport();
    let point = Vec3::new(0.4, -0.7, 0.9);
    let pixel = camera.project(viewport, point).unwrap();
    let region = Rect2D {
        offset: Offset2D {
            x: pixel.x as i32 - 5,
            y: pixel.y as i32 - 5,
        },
        extent: Extent2D {
            width: 11,
            height: 11,
        },
    };
    let narrow = region_projection(camera.projection(1.5), viewport, region);
    let [x, y, _, w] = (narrow * camera.view()).transform(point);
    // The point's pixel is the region's middle one, ±1/11 of clip space.
    let (x, y) = (x / w, y / w);
    let expected = |p: f32| ((p.fract() as f64 + 5.0) / 11.0) * 2.0 - 1.0;
    assert!((x - expected(pixel.x)).abs() < 1e-4 && (y - expected(pixel.y)).abs() < 1e-4);
}

#[test]
fn zoom_scales_the_distance_and_stays_in_range() {
    let mut camera = OrbitCamera::default();
    let start = camera.distance;
    camera.zoom(2.0);
    let closer = camera.distance;
    assert!(closer < start);
    camera.zoom(-2.0);
    assert!((camera.distance - start).abs() < 1e-12);
    camera.zoom(1000.0);
    assert!(camera.distance > 0.0 && camera.distance < closer);
    camera.zoom(-1e6);
    assert!(camera.distance.is_finite());
}

fn pixel_of(camera: &OrbitCamera, point: Vec3) -> [f64; 2] {
    let pixel = camera.project(viewport(), point).unwrap();
    [pixel.x as f64, pixel.y as f64]
}

fn assert_same_pixel(a: [f64; 2], b: [f64; 2]) {
    assert!(
        (a[0] - b[0]).abs() < 1e-2 && (a[1] - b[1]).abs() < 1e-2,
        "{a:?} {b:?}"
    );
}

#[test]
fn orbit_keeps_the_pivot_on_screen() {
    for orthographic in [false, true] {
        let mut camera = OrbitCamera {
            orthographic,
            ..OrbitCamera::default()
        };
        let pivot = Vec3::new(0.8, -0.3, 0.5);
        let before = pixel_of(&camera, pivot);
        camera.orbit_around(40.0, -25.0, pivot);
        assert_same_pixel(before, pixel_of(&camera, pivot));
    }
}

#[test]
fn zoom_at_keeps_the_point_on_screen() {
    let mut camera = OrbitCamera::default();
    let point = Vec3::new(0.6, 0.2, -0.4);
    let before = pixel_of(&camera, point);
    camera.zoom_at(3.0, point);
    assert_same_pixel(before, pixel_of(&camera, point));
}

#[test]
fn pan_moves_the_target_plane_with_the_pointer() {
    for orthographic in [false, true] {
        let mut camera = OrbitCamera {
            orthographic,
            ..OrbitCamera::default()
        };
        let point = camera.target;
        let [x, y] = pixel_of(&camera, point);
        camera.pan(30.0, -12.0, viewport().extent.height);
        assert_same_pixel([x + 30.0, y - 12.0], pixel_of(&camera, point));
    }
}

#[test]
fn orthographic_unproject_inverts_project() {
    let camera = OrbitCamera {
        orthographic: true,
        ..OrbitCamera::default()
    };
    let point = Vec3::new(0.4, -0.7, 0.9);
    let pixel = pixel_of(&camera, point);
    let [_, _, z, w] = (camera.projection(1.5) * camera.view()).transform(point);
    let back = camera.unproject(viewport(), pixel, z / w).unwrap();
    assert!((back - point).length() < 1e-4, "{back:?}");
}

#[test]
fn frame_shows_the_whole_sphere() {
    for orthographic in [false, true] {
        let mut camera = OrbitCamera {
            orthographic,
            ..OrbitCamera::default()
        };
        camera.look(ViewPreset::Front);
        let center = Vec3::new(5.0, 2.0, -1.0);
        camera.frame(center, 3.0, 1.5);
        // Front looks along +Y: the sphere's top and bottom are its extremes
        // on screen, and they stay inside the viewport.
        for point in [center + Vec3::Z * 3.0, center - Vec3::Z * 3.0] {
            let [_, y] = pixel_of(&camera, point);
            assert!(y > 20.0 && y < 820.0, "{y}");
        }
    }
}

#[test]
fn blend_runs_from_start_to_end_the_short_way() {
    let from = OrbitCamera {
        yaw: 3.0,
        ..OrbitCamera::default()
    };
    let to = OrbitCamera {
        yaw: -3.0,
        distance: from.distance * 4.0,
        ..OrbitCamera::default()
    };
    assert_eq!(from.blend(&to, 0.0).yaw, from.yaw);
    let end = from.blend(&to, 1.0);
    assert!((end.distance - to.distance).abs() < 1e-9);
    // The short way from 3 to -3 passes through pi, not 0.
    assert!(from.blend(&to, 0.5).yaw > 3.0);
    assert!((from.blend(&to, 0.5).distance - from.distance * 2.0).abs() < 1e-9);
}

#[test]
fn facing_a_plane_looks_along_its_normal_with_its_right_to_the_right() {
    let mut camera = OrbitCamera::default();
    let viewport = Rect2D { offset: Offset2D { x: 0, y: 0 }, extent: Extent2D { width: 800, height: 600 } };
    let right_of = |camera: &OrbitCamera, direction: Vec3| {
        let a = camera.project(viewport, camera.target).unwrap();
        let b = camera.project(viewport, camera.target + direction).unwrap();
        b - a
    };
    // Up: the plane's X to the right.
    camera.face(Vec3::Z, Vec3::X);
    assert!(camera.forward().dot(-Vec3::Z) > 0.9999);
    let moved = right_of(&camera, Vec3::X);
    assert!(moved.x > 0.0 && moved.y.abs() < moved.x * 1e-3);
    // A plane on its side, turned: seen straight on, level.
    let normal = Vec3::new(1.0, 1.0, 0.0).normalize();
    camera.face(normal, Vec3::new(-1.0, 1.0, 0.0).normalize());
    assert!((camera.forward() + normal).length() < 1e-12);
    // Down: Y to the right where asked.
    camera.face(-Vec3::Z, Vec3::Y);
    let moved = right_of(&camera, Vec3::Y);
    assert!(moved.x > 0.0 && moved.y.abs() < moved.x * 1e-3);
}

/// The body pipelines declare only the attributes their entry points read,
/// so the validation layer has nothing to warn about.
#[test]
fn entry_points_read_only_what_they_use() {
    use iron_oxide::graphics::spirv::input_locations;
    let mesh = include_bytes!("../../spv/mesh.spv");
    // Position, normal, face; the placement, the normal axes and the state.
    assert_eq!(input_locations(mesh, "vsmain"), Some(vec![0, 1, 2, 5, 6, 7, 8, 9, 10, 11, 12]));
    // The pick needs neither normals nor the highlight state.
    assert_eq!(input_locations(mesh, "vspick"), Some(vec![0, 2, 5, 6, 7, 8]));
    let edge = include_bytes!("../../spv/edge.spv");
    assert_eq!(input_locations(edge, "vsmain"), Some(vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 12]));
    assert_eq!(input_locations(edge, "nothing"), None);
    assert_eq!(input_locations(b"not spir-v", "vsmain"), None);
}

#[test]
fn a_dimension_label_stands_off_its_line_and_icons_sit_beside_it() {
    use crate::math::Transform;
    use crate::render::sketch_marks;
    use crate::sketch::{Constraint, Sketch};

    let mut sketch = Sketch::new();
    let (p, q) = (sketch.add_point([-1.0, 0.5]), sketch.add_point([1.0, 0.5]));
    let line = sketch.add_line(p, q).unwrap();
    let level = sketch.constrain(Constraint::Horizontal(line)).unwrap();
    let length = sketch.constrain(Constraint::Length { line, value: 2.0 }).unwrap();
    let camera = OrbitCamera::default();
    let viewport = viewport();
    let marks = sketch_marks(&sketch, Transform::IDENTITY, &camera, viewport, 1.0);
    assert_eq!(marks.len(), 2);
    let middle = camera.project(viewport, Vec3::new(0.0, 0.5, 0.0)).unwrap();
    for mark in &marks {
        let off = (mark.at - middle).len();
        assert!(off > 4.0 && off < 60.0, "{mark:?} {middle:?}");
        assert!(mark.contains(mark.at, 1.0));
    }
    let label = marks.iter().find(|m| m.constraint == length).unwrap();
    let icon = marks.iter().find(|m| m.constraint == level).unwrap();
    assert!(!label.contains(icon.at, 1.0), "the label and the icon overlap");
}

#[test]
fn a_constraint_between_two_curves_shows_beside_each_and_one_with_a_point_once() {
    use crate::math::Transform;
    use crate::render::sketch_marks;
    use crate::sketch::{Constraint, Sketch};

    let mut sketch = Sketch::new();
    let (a, b) = (sketch.add_point([-1.0, 0.8]), sketch.add_point([1.0, 0.8]));
    let (c, d) = (sketch.add_point([-1.2, -0.8]), sketch.add_point([1.2, -0.8]));
    let top = sketch.add_line(a, b).unwrap();
    let bottom = sketch.add_line(c, d).unwrap();
    let equal = sketch.constrain(Constraint::Equal(top, bottom)).unwrap();
    let free = sketch.add_point([0.0, 0.0]);
    let on = sketch.constrain(Constraint::PointOnLine(free, top)).unwrap();
    let camera = OrbitCamera::default();
    let viewport = viewport();
    let marks = sketch_marks(&sketch, Transform::IDENTITY, &camera, viewport, 1.0);
    let of = |id| marks.iter().filter(|m| m.constraint == id).map(|m| m.at).collect::<Vec<_>>();
    let near = |at: iron_oxide::primitives::Vec2<f32>, y: f64| {
        let middle = camera.project(viewport, Vec3::new(0.0, y, 0.0)).unwrap();
        (at - middle).len() < 60.0
    };
    let equal = of(equal);
    assert_eq!(equal.len(), 2, "beside both lines");
    assert!(equal.iter().any(|&at| near(at, 0.8)) && equal.iter().any(|&at| near(at, -0.8)));
    let on = of(on);
    assert_eq!(on.len(), 1, "once, beside the line");
    assert!(near(on[0], 0.8));
}

#[test]
fn a_view_widget_ball_looks_from_its_axis_end() {
    for axis in 0..3 {
        for positive in [true, false] {
            let preset = ViewPreset::looking_at(axis, positive);
            let mut camera = OrbitCamera::default();
            camera.look(preset);
            let end = [Vec3::X, Vec3::Y, Vec3::Z][axis] * if positive { 1.0 } else { -1.0 };
            // The view looks from the ball's end straight toward the centre.
            assert!(camera.forward().dot(end) < -1.0 + 1e-12, "{preset:?}");
            assert!(camera.faces(end), "{preset:?}");
            assert_eq!(ViewPreset::looking_at(axis, !positive), preset.opposite());
        }
    }
}

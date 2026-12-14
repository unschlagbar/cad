//! The view widget in the viewport's top right corner, as Blender's
//! navigation gizmo: a ball per axis end, turned with the camera, the
//! positive ones filled with their letter and joined to the centre, the
//! negative ones rings. A click on a ball looks along it, a drag on the
//! widget orbits (`app/view.rs`).

use iron_oxide::{
    graphics::formats::RGBA,
    primitives::Vec2,
    ui::{FontSize, Overlay, OverlayText, Stroke},
};
use pyronyx::vk::Rect2D;

use super::{OrbitCamera, ViewPreset, gizmo::axis_color};
use crate::math::Vec3;

/// From the centre to a ball's centre, logical pixels.
const LENGTH: f32 = 32.0;
const BALL: f32 = 9.0;
/// From the viewport's edges to the widget's disc, logical pixels.
const MARGIN: f32 = 12.0;
const LINE_WIDTH: f32 = 2.0;
const RING_WIDTH: f32 = 1.5;
/// How much of its axis's colour a negative ball's fill takes over `GROUND`.
const RING_FILL: f32 = 0.3;
const GROUND: RGBA = RGBA::rgb(0x2b, 0x2a, 0x28);
const LETTER: RGBA = RGBA::rgb(0x14, 0x14, 0x14);
const LETTERS: [&str; 3] = ["X", "Y", "Z"];
const AXES: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];

/// What a press on the widget lands on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NavHit {
    /// A ball: the view that looks along its axis toward the centre.
    Ball(ViewPreset),
    /// The widget's disc around the balls.
    Disc,
}

pub struct Navigator {
    letters: [OverlayText; 3],
    /// Where the last frame drew it: the hit test runs against it.
    screen: Option<Screen>,
}

#[derive(Clone, Copy)]
struct Screen {
    center: Vec2<f32>,
    /// The balls' centres: +X, +Y, +Z, then -X, -Y, -Z.
    balls: [Vec2<f32>; 6],
    /// Each ball's depth along the view: the smallest is in front.
    depth: [f64; 6],
    scale_factor: f32,
}

impl Default for Navigator {
    fn default() -> Self {
        Self { letters: std::array::from_fn(|_| OverlayText::new(FontSize::Small, LETTER)), screen: None }
    }
}

impl Navigator {
    /// Draws the widget for `camera` into the corner of `viewport`, above
    /// everything drawn before it.
    pub fn draw(&mut self, overlay: &mut Overlay, camera: &OrbitCamera, viewport: Rect2D, scale_factor: f32) {
        let reach = (LENGTH + BALL + MARGIN) * scale_factor;
        let center = Vec2::new(
            viewport.offset.x as f32 + viewport.extent.width as f32 - reach,
            viewport.offset.y as f32 + reach,
        );
        let (right, up) = camera.right_up();
        let forward = camera.forward();
        let length = LENGTH * scale_factor;
        let mut balls = [center; 6];
        let mut depth = [0.0; 6];
        for i in 0..6 {
            let axis = AXES[i % 3] * if i < 3 { 1.0 } else { -1.0 };
            balls[i] = center + Vec2::new(axis.dot(right) as f32, -axis.dot(up) as f32) * length;
            depth[i] = axis.dot(forward);
        }
        self.screen = Some(Screen { center, balls, depth, scale_factor });

        // Back to front, each ball on its own level, so a nearer one covers
        // a farther one's letter too.
        let mut order = [0, 1, 2, 3, 4, 5];
        order.sort_by(|&a, &b| depth[b].total_cmp(&depth[a]));
        let radius = BALL * scale_factor;
        let size = Vec2::new(radius, radius) * 2.0;
        for i in order {
            overlay.raise();
            let color = axis_color(i % 3);
            if i < 3 {
                overlay.line(center, balls[i], Stroke::solid(color, LINE_WIDTH));
                overlay.panel(balls[i], size, BALL, color, Stroke::solid(color, 0.0));
                overlay.text(&mut self.letters[i], LETTERS[i], balls[i]);
            } else {
                let fill = mix(GROUND, color, RING_FILL);
                overlay.panel(balls[i], size, BALL, fill, Stroke::solid(color, RING_WIDTH));
            }
        }
    }

    /// What the cursor at `cursor` (physical pixels) is over: a ball, else
    /// the disc, else nothing.
    pub fn hit(&self, cursor: Vec2<f32>) -> Option<NavHit> {
        let screen = self.screen?;
        let s = screen.scale_factor;
        if distance(cursor, screen.center) > (LENGTH + BALL) * s {
            return None;
        }
        // Where balls overlap, the one in front, as drawn.
        let ball = (0..6)
            .filter(|&i| distance(cursor, screen.balls[i]) <= BALL * s)
            .min_by(|&a, &b| screen.depth[a].total_cmp(&screen.depth[b]));
        Some(match ball {
            Some(i) => NavHit::Ball(ViewPreset::looking_at(i % 3, i < 3)),
            None => NavHit::Disc,
        })
    }
}

fn mix(a: RGBA, b: RGBA, t: f32) -> RGBA {
    let c = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    RGBA::rgb(c(a.r, b.r), c(a.g, b.g), c(a.b, b.b))
}

fn distance(a: Vec2<f32>, b: Vec2<f32>) -> f32 {
    let d = a - b;
    (d.x * d.x + d.y * d.y).sqrt()
}

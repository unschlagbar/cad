//! The axis gizmo: three axis handles and a centre handle at a point in the
//! model (the selection's pivot), the same size on screen at every zoom,
//! highlighted under the cursor. Drawn through the UI's overlay, on top of
//! the model.

use iron_oxide::{
    graphics::formats::RGBA,
    primitives::Vec2,
    ui::{Overlay, Stroke},
};
use pyronyx::vk::Rect2D;

use super::OrbitCamera;
use crate::math::Vec3;

/// Axis length on screen, in logical pixels.
const LENGTH: f32 = 80.0;
const CENTER_RADIUS: f32 = 6.0;
/// How close the cursor must come to a handle to hover it, in logical pixels.
const REACH: f32 = 6.0;
const ARROW: f32 = 10.0;
const WIDTH: f32 = 2.0;
const HOVER_WIDTH: f32 = 3.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    X,
    Y,
    Z,
    Center,
}

const AXES: [(Handle, Vec3, RGBA); 3] = [
    (
        Handle::X,
        Vec3::new(1.0, 0.0, 0.0),
        RGBA::rgb(0xff, 0x33, 0x52),
    ),
    (
        Handle::Y,
        Vec3::new(0.0, 1.0, 0.0),
        RGBA::rgb(0x8b, 0xdc, 0x00),
    ),
    (
        Handle::Z,
        Vec3::new(0.0, 0.0, 1.0),
        RGBA::rgb(0x28, 0x90, 0xff),
    ),
];
const CENTER: RGBA = RGBA::rgb(0xee, 0xea, 0xe5);

/// The colour of axis `i` (0 for X, 1 for Y, 2 for Z), shared by everything
/// that shows an axis.
pub fn axis_color(i: usize) -> RGBA {
    AXES[i].2
}

#[derive(Default)]
pub struct Gizmo {
    hovered: Option<Handle>,
    /// Where the last frame drew the handles: the hover test runs against it.
    screen: Option<Screen>,
}

#[derive(Clone, Copy)]
struct Screen {
    origin: Vec2<f32>,
    tips: [Vec2<f32>; 3],
    scale_factor: f32,
}

impl Gizmo {
    pub fn hovered(&self) -> Option<Handle> {
        self.hovered
    }

    /// Draws the gizmo at `origin`, or with `None` hides it, so nothing
    /// hovers it either.
    pub fn draw(
        &mut self,
        overlay: &mut Overlay,
        origin: Option<Vec3>,
        camera: &OrbitCamera,
        viewport: Rect2D,
        scale_factor: f32,
    ) {
        self.screen = origin.and_then(|origin| place(origin, camera, viewport, scale_factor));
        let Some(screen) = self.screen else {
            return;
        };

        let width = |handle| {
            if self.hovered == Some(handle) {
                HOVER_WIDTH
            } else {
                WIDTH
            }
        };
        for ((handle, _, color), tip) in AXES.iter().zip(screen.tips) {
            overlay.arrow(
                screen.origin,
                tip,
                ARROW,
                Stroke::solid(*color, width(*handle)),
            );
        }
        let center = Stroke::solid(CENTER, width(Handle::Center));
        let radius = CENTER_RADIUS * scale_factor;
        overlay.arc(screen.origin, radius, 0.0, std::f32::consts::TAU, center);
    }

    /// Updates the hover for the cursor at `cursor`, or none over the
    /// viewport. Returns whether it changed.
    pub fn hover(&mut self, cursor: Option<Vec2<f32>>) -> bool {
        let hovered = cursor.zip(self.screen).and_then(|(cursor, screen)| {
            let reach = REACH * screen.scale_factor;
            if distance(cursor, screen.origin) <= CENTER_RADIUS * screen.scale_factor + reach {
                return Some(Handle::Center);
            }
            AXES.iter()
                .zip(screen.tips)
                .map(|((handle, _, _), tip)| {
                    (*handle, segment_distance(cursor, screen.origin, tip))
                })
                .filter(|(_, d)| *d <= reach)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(handle, _)| handle)
        });
        let changed = hovered != self.hovered;
        self.hovered = hovered;
        changed
    }
}

fn place(
    origin: Vec3,
    camera: &OrbitCamera,
    viewport: Rect2D,
    scale_factor: f32,
) -> Option<Screen> {
    let length =
        camera.world_per_pixel(viewport.extent.height, origin) * (LENGTH * scale_factor) as f64;
    let on_screen = camera.project(viewport, origin)?;
    let mut tips = [on_screen; 3];
    for (tip, (_, axis, _)) in tips.iter_mut().zip(AXES) {
        *tip = camera.project(viewport, origin + axis * length)?;
    }
    Some(Screen {
        origin: on_screen,
        tips,
        scale_factor,
    })
}

fn distance(a: Vec2<f32>, b: Vec2<f32>) -> f32 {
    let d = a - b;
    (d.x * d.x + d.y * d.y).sqrt()
}

fn segment_distance(p: Vec2<f32>, a: Vec2<f32>, b: Vec2<f32>) -> f32 {
    let ab = b - a;
    let ap = p - a;
    let len2 = ab.x * ab.x + ab.y * ab.y;
    let t = if len2 > 0.0 {
        ((ap.x * ab.x + ap.y * ab.y) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    distance(p, a + ab * t)
}

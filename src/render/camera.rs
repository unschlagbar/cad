//! The viewport camera: orbits a target point, Z up.

use std::f64::consts::FRAC_PI_2;

use iron_oxide::primitives::Vec2;
use pyronyx::vk::Rect2D;

use crate::math::{Mat4, Vec3};

/// Radians of orbit per pixel of mouse movement.
const ORBIT_PER_PIXEL: f64 = 0.008;
/// Keeps the view direction off the up axis, where `look_at` has no defined side.
const MAX_PITCH: f64 = FRAC_PI_2 - 0.01;

#[derive(Clone, Copy)]
pub struct OrbitCamera {
    pub target: Vec3,
    pub distance: f64,
    /// Around +Z, from +X towards +Y.
    pub yaw: f64,
    /// Elevation above the XY plane.
    pub pitch: f64,
    pub fov_y: f64,
    pub near: f64,
}

impl OrbitCamera {
    pub fn eye(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        self.target + Vec3::new(cp * cy, cp * sy, sp) * self.distance
    }

    pub fn view(&self) -> Mat4 {
        Mat4::look_at(self.eye(), self.target, Vec3::Z)
    }

    pub fn projection(&self, aspect: f64) -> Mat4 {
        Mat4::perspective_reverse_z(self.fov_y, aspect, self.near)
    }

    /// Where `point` appears in `viewport`, in physical pixels; `None` behind
    /// the camera.
    pub fn project(&self, viewport: Rect2D, point: Vec3) -> Option<Vec2<f32>> {
        let (w, h) = (viewport.extent.width as f64, viewport.extent.height as f64);
        let view_projection = self.projection(w / h) * self.view();
        let [x, y, _, cw] = view_projection.transform(point);
        if cw <= self.near {
            return None;
        }
        // Clip space has y down, like the window.
        Some(Vec2::new(
            (viewport.offset.x as f64 + (x / cw * 0.5 + 0.5) * w) as f32,
            (viewport.offset.y as f64 + (y / cw * 0.5 + 0.5) * h) as f32,
        ))
    }

    /// The world length one pixel covers at `point`'s depth, so something
    /// drawn there can keep its size on screen.
    pub fn world_per_pixel(&self, viewport_height: u32, point: Vec3) -> f64 {
        let [_, _, z, _] = self.view().transform(point);
        // The view looks down -Z.
        -z * 2.0 * (self.fov_y / 2.0).tan() / viewport_height as f64
    }

    /// Looks at the target from `view`, keeping the distance.
    pub fn look(&mut self, view: ViewPreset) {
        let iso = Self::default();
        (self.yaw, self.pitch) = match view {
            ViewPreset::Top => (-FRAC_PI_2, MAX_PITCH),
            ViewPreset::Front => (-FRAC_PI_2, 0.0),
            ViewPreset::Right => (0.0, 0.0),
            ViewPreset::Iso => (iso.yaw, iso.pitch),
        };
    }

    /// Dragging right turns the model right, dragging down tilts it towards the
    /// viewer: the camera moves the opposite way.
    pub fn orbit(&mut self, dx: f64, dy: f64) {
        self.yaw -= dx * ORBIT_PER_PIXEL;
        self.pitch = (self.pitch + dy * ORBIT_PER_PIXEL).clamp(-MAX_PITCH, MAX_PITCH);
    }
}

/// A standard direction to look at the model from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewPreset {
    /// From +Z.
    Top,
    /// From -Y.
    Front,
    /// From +X.
    Right,
    Iso,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            target: Vec3::ZERO,
            distance: 6.0,
            yaw: -FRAC_PI_2 + 0.6,
            pitch: 0.45,
            fov_y: 40f64.to_radians(),
            near: 0.01,
        }
    }
}

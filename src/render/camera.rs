//! The viewport camera: orbits a target point, Z up, in perspective or
//! orthographic projection.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use iron_oxide::primitives::Vec2;
use pyronyx::vk::Rect2D;

use crate::math::{Mat4, Vec3, ray_plane};

/// Radians of orbit per pixel of mouse movement.
const ORBIT_PER_PIXEL: f64 = 0.008;
/// Straight down or up: Z stays up as far as it can, and the view's sides come
/// from the yaw, so they stay defined there.
const MAX_PITCH: f64 = FRAC_PI_2;
/// How near a direction must come to Z to count as straight up or down.
const VERTICAL: f64 = 1.0 - 1e-9;
/// How much one wheel notch shortens the distance to the target.
const ZOOM_PER_NOTCH: f64 = 0.85;
/// Distance to the target, in model units: beyond the near plane, and short
/// of where f64 positions stop meaning anything at model scale.
const MIN_DISTANCE: f64 = 0.05;
const MAX_DISTANCE: f64 = 1e5;
/// The orthographic depth range reaches this many distances to each side of
/// the target. Depth is linear there, so the range costs precision.
const ORTHO_DEPTH: f64 = 100.0;
/// Room around what is framed, as a factor on its radius.
const FRAME_MARGIN: f64 = 1.1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbitCamera {
    pub target: Vec3,
    pub distance: f64,
    /// Around +Z, from +X towards +Y.
    pub yaw: f64,
    /// Elevation above the XY plane.
    pub pitch: f64,
    pub fov_y: f64,
    pub near: f64,
    /// Orthographic shows the target plane at the size perspective shows it.
    pub orthographic: bool,
}

impl OrbitCamera {
    pub fn eye(&self) -> Vec3 {
        self.target - self.forward() * self.distance
    }

    /// The unit view direction.
    pub fn forward(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        -Vec3::new(cp * cy, cp * sy, sp)
    }

    /// The view's right and up directions. Right is level, from the yaw
    /// alone, so it holds when the view looks straight down or up.
    pub fn right_up(&self) -> (Vec3, Vec3) {
        let (sy, cy) = self.yaw.sin_cos();
        let right = Vec3::new(-sy, cy, 0.0);
        (right, right.cross(self.forward()))
    }

    pub fn view(&self) -> Mat4 {
        Mat4::look_at(self.eye(), self.target, self.right_up().1)
    }

    /// Half the height the view shows at the target's depth.
    fn half_height(&self) -> f64 {
        self.distance * (self.fov_y / 2.0).tan()
    }

    pub fn projection(&self, aspect: f64) -> Mat4 {
        match self.orthographic {
            false => Mat4::perspective_reverse_z(self.fov_y, aspect, self.near),
            true => {
                let depth = ORTHO_DEPTH * self.distance;
                Mat4::orthographic_reverse_z(self.half_height(), aspect, self.distance, depth)
            }
        }
    }

    /// What one view unit toward the eye adds to clip depth at a point's
    /// depth, per unit of that depth: lines pulled by a fraction of their
    /// distance stay on the faces they mark in either projection.
    pub fn depth_unit(&self) -> f64 {
        match self.orthographic {
            // Clip depth is `near`; depth over w falls with distance.
            false => self.near,
            true => 1.0 / (2.0 * ORTHO_DEPTH),
        }
    }

    /// Where `point` appears in `viewport`, in physical pixels; `None` behind
    /// the camera.
    pub fn project(&self, viewport: Rect2D, point: Vec3) -> Option<Vec2<f32>> {
        let (w, h) = (viewport.extent.width as f64, viewport.extent.height as f64);
        let view_projection = self.projection(w / h) * self.view();
        let [x, y, z, cw] = view_projection.transform(point);
        if cw <= 0.0 || z > cw {
            return None;
        }
        // Clip space has y down, like the window.
        Some(Vec2::new(
            (viewport.offset.x as f64 + (x / cw * 0.5 + 0.5) * w) as f32,
            (viewport.offset.y as f64 + (y / cw * 0.5 + 0.5) * h) as f32,
        ))
    }

    /// The world point at `pixel` in `viewport` (physical pixels) whose depth
    /// buffer value is `depth`; `None` at infinity (depth 0 in perspective).
    pub fn unproject(&self, viewport: Rect2D, pixel: [f64; 2], depth: f64) -> Option<Vec3> {
        if depth <= 0.0 && !self.orthographic {
            return None;
        }
        let (w, h) = (viewport.extent.width as f64, viewport.extent.height as f64);
        let inverse = (self.projection(w / h) * self.view()).inverse()?;
        let ndc = Vec3::new(
            (pixel[0] - viewport.offset.x as f64) / w * 2.0 - 1.0,
            (pixel[1] - viewport.offset.y as f64) / h * 2.0 - 1.0,
            depth,
        );
        let [x, y, z, cw] = inverse.transform(ndc);
        Some(Vec3::new(x, y, z) * (1.0 / cw))
    }

    /// The ray through `pixel` (physical pixels, anywhere, also outside
    /// `viewport`): a point on the near plane and the direction away from the eye.
    pub fn ray(&self, viewport: Rect2D, pixel: [f64; 2]) -> Option<(Vec3, Vec3)> {
        // Depth 1 is the near plane, 0.5 lies further along the same ray.
        let near = self.unproject(viewport, pixel, 1.0)?;
        let along = self.unproject(viewport, pixel, 0.5)? - near;
        Some((near, along))
    }

    /// The point under `pixel` at the target's depth: where a zoom without
    /// anything under the cursor goes.
    pub fn point_at_target_depth(&self, viewport: Rect2D, pixel: [f64; 2]) -> Option<Vec3> {
        let (near, along) = self.ray(viewport, pixel)?;
        ray_plane(near, along, self.target, self.forward())
    }

    /// The world length one pixel covers at `point`'s depth, so something
    /// drawn there can keep its size on screen.
    pub fn world_per_pixel(&self, viewport_height: u32, point: Vec3) -> f64 {
        let depth = match self.orthographic {
            false => (point - self.eye()).dot(self.forward()),
            true => self.distance,
        };
        depth * 2.0 * (self.fov_y / 2.0).tan() / viewport_height as f64
    }

    /// How far off its surface a point read from the depth buffer at
    /// `point`'s depth can lie: a few f32 steps of depth, which cover the
    /// rasterizer's interpolation too.
    pub fn depth_precision(&self, point: Vec3) -> f64 {
        const STEPS: f64 = 16.0 * f32::EPSILON as f64;
        match self.orthographic {
            // Depth is near over the view depth: a relative step is one of the view depth.
            false => STEPS * (point - self.eye()).dot(self.forward()),
            true => STEPS * 2.0 * ORTHO_DEPTH * self.distance,
        }
    }

    /// Moves toward the target by `notches` wheel notches, away for negative
    /// ones. Each notch scales the distance by the same factor, so a zoom
    /// feels the same at every scale.
    pub fn zoom(&mut self, notches: f64) {
        self.zoom_at(notches, self.target);
    }

    /// Zooms by `notches` toward `point`, which stays where it is on screen.
    pub fn zoom_at(&mut self, notches: f64, point: Vec3) {
        let distance =
            (self.distance * ZOOM_PER_NOTCH.powf(notches)).clamp(MIN_DISTANCE, MAX_DISTANCE);
        let factor = distance / self.distance;
        self.target = point + (self.target - point) * factor;
        self.distance = distance;
    }

    /// Moves the view with a drag of `dx`, `dy` pixels: the model follows the
    /// pointer at the target's depth.
    pub fn pan(&mut self, dx: f64, dy: f64, viewport_height: u32) {
        let per_pixel = self.world_per_pixel(viewport_height, self.target);
        let (right, up) = self.right_up();
        self.target = self.target - right * (dx * per_pixel) + up * (dy * per_pixel);
    }

    /// Looks at the target from `view`, keeping the distance.
    pub fn look(&mut self, view: ViewPreset) {
        let iso = Self::default();
        (self.yaw, self.pitch) = match view {
            ViewPreset::Top => (-FRAC_PI_2, MAX_PITCH),
            ViewPreset::Bottom => (-FRAC_PI_2, -MAX_PITCH),
            ViewPreset::Front => (-FRAC_PI_2, 0.0),
            ViewPreset::Back => (FRAC_PI_2, 0.0),
            ViewPreset::Right => (0.0, 0.0),
            ViewPreset::Left => (PI, 0.0),
            ViewPreset::Iso => (iso.yaw, iso.pitch),
        };
    }

    /// Whether the view looks straight at a plane facing along `normal`
    /// (either way).
    pub fn faces(&self, normal: Vec3) -> bool {
        self.forward().dot(normal).abs() >= VERTICAL
    }

    /// Looks at a plane from its front, along `-normal`, its direction
    /// `right` running to the right; Z stays up, so only a plane facing up
    /// or down turns to `right`, and one facing sideways shows it level.
    pub fn face(&mut self, normal: Vec3, right: Vec3) {
        (self.pitch, self.yaw) = match normal.z.abs() >= VERTICAL {
            true => (MAX_PITCH.copysign(normal.z), (-right.x).atan2(right.y)),
            false => (normal.z.asin(), normal.y.atan2(normal.x)),
        };
    }

    /// Dragging right turns the model right, dragging down tilts it towards the
    /// viewer: the camera moves the opposite way, around `pivot`, which stays
    /// where it is on screen.
    pub fn orbit_around(&mut self, dx: f64, dy: f64, pivot: Vec3) {
        let [x, y, z, _] = self.view().transform(pivot);
        self.yaw -= dx * ORBIT_PER_PIXEL;
        self.pitch = (self.pitch + dy * ORBIT_PER_PIXEL).clamp(-MAX_PITCH, MAX_PITCH);
        // The pivot keeps its view coordinates: x right, y up, z backward.
        let forward = self.forward();
        let (right, up) = self.right_up();
        let eye = pivot - (right * x + up * y - forward * z);
        self.target = eye + forward * self.distance;
    }

    /// Looks at the sphere around `center` with `radius` from the current
    /// direction, so it fills the view with a margin.
    pub fn frame(&mut self, center: Vec3, radius: f64, aspect: f64) {
        let half = (self.fov_y / 2.0).tan();
        // The narrower of the two view angles decides.
        let half_narrow = half.min(half * aspect);
        let radius = radius.max(MIN_DISTANCE) * FRAME_MARGIN;
        self.target = center;
        self.distance = match self.orthographic {
            false => radius / half_narrow.atan().sin(),
            true => radius / half_narrow,
        }
        .clamp(MIN_DISTANCE, MAX_DISTANCE);
    }

    /// The camera `t` of the way from `self` to `to`, eased in and out. Yaw
    /// turns the short way round, and distance changes by equal factors. The
    /// projection is `to`'s.
    pub fn blend(&self, to: &Self, t: f64) -> Self {
        let t = t.clamp(0.0, 1.0);
        let s = t * t * (3.0 - 2.0 * t);
        let yaw_step = (to.yaw - self.yaw + PI).rem_euclid(TAU) - PI;
        Self {
            target: self.target + (to.target - self.target) * s,
            distance: self.distance * (to.distance / self.distance).powf(s),
            yaw: self.yaw + yaw_step * s,
            pitch: self.pitch + (to.pitch - self.pitch) * s,
            ..*to
        }
    }
}

/// A standard direction to look at the model from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewPreset {
    /// From +Z.
    Top,
    /// From -Z.
    Bottom,
    /// From -Y.
    Front,
    /// From +Y.
    Back,
    /// From +X.
    Right,
    /// From -X.
    Left,
    Iso,
}

impl ViewPreset {
    /// The view from the end of axis `axis` (0 for X, 1 for Y, 2 for Z) on
    /// its positive or negative side.
    pub fn looking_at(axis: usize, positive: bool) -> Self {
        const SIDES: [[ViewPreset; 2]; 3] = [
            [ViewPreset::Right, ViewPreset::Left],
            [ViewPreset::Back, ViewPreset::Front],
            [ViewPreset::Top, ViewPreset::Bottom],
        ];
        SIDES[axis][usize::from(!positive)]
    }

    /// The view from the other side; the isometric view has none.
    pub fn opposite(self) -> Self {
        match self {
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
            Self::Front => Self::Back,
            Self::Back => Self::Front,
            Self::Right => Self::Left,
            Self::Left => Self::Right,
            Self::Iso => Self::Iso,
        }
    }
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
            orthographic: false,
        }
    }
}

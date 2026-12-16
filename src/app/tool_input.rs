//! What the modal tools (`G`, `R`, `S`, extrude, revolve, pull) read their value
//! from: a virtual cursor summed from raw motion, its turn around a point on
//! screen, a typed number, the modifier keys, and the snap steps of a length
//! and an angle.

use std::f64::consts::{PI, TAU};

use iron_oxide::ui::parse_number;
use pyronyx::vk::Rect2D;

use crate::{
    math::{Vec3, ray_plane},
    render::{OrbitCamera, Unit},
};

/// Where the view looks along a line closer than this, the pointer's
/// vertical motion drags along it: the sine of 10°.
const ALONG_VIEW: f64 = 0.17;

/// The characters a value is typed with.
pub const TYPED: &str = "0123456789.,-";
/// Motion and snap steps with Shift count this much.
pub const FINE: f64 = 0.1;
/// A turn's snap step, degrees.
const SNAP_ANGLE: f64 = 15.0;
/// A length's snap step is the smallest power of ten of the display unit
/// at least this long on screen, in logical pixels.
const SNAP_PIXELS: f64 = 12.0;

/// The modifier keys as a tool reads them.
#[derive(Clone, Copy, Debug, Default)]
pub struct Keys {
    /// Ctrl: snap to steps.
    pub snap: bool,
    /// Shift: finer steps.
    pub fine: bool,
}

/// The cursor a tool reads while the real one is held still: where it
/// started and where raw motion has taken it since, physical pixels,
/// unwrapped, so it runs on past the viewport's edges.
#[derive(Clone, Copy, Debug)]
pub struct VirtualCursor {
    pub start: [f64; 2],
    pub now: [f64; 2],
    viewport: Rect2D,
}

impl VirtualCursor {
    pub fn new(viewport: Rect2D, at: [f64; 2]) -> Self {
        Self { start: at, now: at, viewport }
    }

    /// Raw motion of `dx`, `dy` pixels; Shift counts a tenth.
    pub fn motion(&mut self, dx: f64, dy: f64, keys: Keys) {
        let scale = if keys.fine { FINE } else { 1.0 };
        self.now = [self.now[0] + dx * scale, self.now[1] + dy * scale];
    }

    /// As drawn: wrapped into the viewport.
    pub fn on_screen(&self) -> [f64; 2] {
        let v = self.viewport;
        let wrap = |p: f64, start: i32, size: u32| start as f64 + (p - start as f64).rem_euclid(size.max(1) as f64);
        [wrap(self.now[0], v.offset.x, v.extent.width), wrap(self.now[1], v.offset.y, v.extent.height)]
    }
}

/// How far the virtual cursor turned around a point on screen since a tool
/// started, clockwise, whole turns included.
#[derive(Clone, Copy, Debug)]
pub struct ScreenTurn {
    /// Physical pixels; `None` where the point is not on screen.
    pub pivot: Option<[f64; 2]>,
    pub turned: f64,
}

impl ScreenTurn {
    pub fn new(pivot: Option<[f64; 2]>) -> Self {
        Self { pivot, turned: 0.0 }
    }

    /// The screen angle of `pixel` around the pivot, `None` on top of it.
    fn angle(&self, pixel: [f64; 2]) -> Option<f64> {
        let pivot = self.pivot?;
        let (x, y) = (pixel[0] - pivot[0], pixel[1] - pivot[1]);
        (x.hypot(y) >= 1.0).then(|| y.atan2(x))
    }

    /// The cursor moved from `before` to `after`.
    pub fn follow(&mut self, before: [f64; 2], after: [f64; 2]) {
        if let (Some(before), Some(after)) = (self.angle(before), self.angle(after)) {
            self.turned += wrap_angle(after - before);
        }
    }

    /// Starts over with the turn from `start` to `now`, less than half a turn.
    pub fn restart(&mut self, start: [f64; 2], now: [f64; 2]) {
        self.turned = match (self.angle(start), self.angle(now)) {
            (Some(from), Some(to)) => wrap_angle(to - from),
            _ => 0.0,
        };
    }
}

/// `angle` into -π..π.
fn wrap_angle(angle: f64) -> f64 {
    (angle + PI).rem_euclid(TAU) - PI
}

/// The snap step of an angle, radians: 15°, a tenth of it with `fine`.
pub fn angle_step(fine: bool) -> f64 {
    let step = SNAP_ANGLE.to_radians();
    if fine { step * FINE } else { step }
}

/// A value typed while a tool runs, which takes over from the pointer.
#[derive(Clone, Debug, Default)]
pub struct Typed(String);

impl Typed {
    /// Types `c`, one of [`TYPED`]; a minus flips the sign.
    pub fn type_char(&mut self, c: char) {
        match c {
            '-' => match self.0.strip_prefix('-') {
                Some(rest) => self.0 = rest.to_owned(),
                None => self.0.insert(0, '-'),
            },
            c => self.0.push(c),
        }
    }

    pub fn backspace(&mut self) {
        self.0.pop();
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn typing(&self) -> bool {
        !self.0.is_empty()
    }

    /// The number typed, `None` while it is none (empty, or only a sign).
    pub fn value(&self) -> Option<f64> {
        parse_number(&self.0, &[])
    }

    pub fn text(&self) -> &str {
        &self.0
    }
}

pub fn snap(value: f64, step: f64) -> f64 {
    (value / step).round() * step
}

/// The snap step of a length at `at`, millimetres: the smallest power of
/// ten of the display unit at least [`SNAP_PIXELS`] long on screen there,
/// a tenth of it with `fine`. `scale` is the UI scale factor.
pub fn length_step(camera: &OrbitCamera, viewport: Rect2D, at: Vec3, unit: Unit, scale: f32, fine: bool) -> f64 {
    let length = camera.world_per_pixel(viewport.extent.height, at) * SNAP_PIXELS * scale as f64;
    let step = unit.to_mm(10f64.powf(unit.length(length).log10().ceil()));
    if fine { step * FINE } else { step }
}

/// A length dragged along a line through a point, read as decided when the
/// tool starts: where the pointer meets the plane through the line that
/// faces the view most, or, where the view looks along the line within 10°,
/// from the pointer's vertical motion, up toward the viewer.
#[derive(Clone, Copy, Debug)]
pub struct AlongLine {
    pub pivot: Vec3,
    /// Unit.
    pub direction: Vec3,
    camera: OrbitCamera,
    viewport: Rect2D,
    reading: Reading,
}

#[derive(Clone, Copy, Debug)]
enum Reading {
    /// The normal of the plane through the line facing the view most.
    Plane(Vec3),
    /// Millimetres per pixel of upward motion, negative where the line
    /// points away from the viewer.
    Vertical(f64),
}

impl AlongLine {
    pub fn new(pivot: Vec3, direction: Vec3, camera: OrbitCamera, viewport: Rect2D) -> Self {
        let forward = camera.forward();
        let side = forward - direction * forward.dot(direction);
        let reading = match side.length() < ALONG_VIEW {
            true => {
                let per_pixel = camera.world_per_pixel(viewport.extent.height, pivot);
                Reading::Vertical(if direction.dot(forward) < 0.0 { per_pixel } else { -per_pixel })
            }
            false => Reading::Plane(side),
        };
        Self { pivot, direction, camera, viewport, reading }
    }

    /// How far `pointer` dragged along the line since its start.
    pub fn dragged(&self, pointer: &VirtualCursor) -> f64 {
        match self.reading {
            Reading::Plane(facing) => {
                let on_plane = |pixel| {
                    let (origin, direction) = self.camera.ray(self.viewport, pixel)?;
                    ray_plane(origin, direction, self.pivot, facing)
                };
                match (on_plane(pointer.start), on_plane(pointer.now)) {
                    (Some(from), Some(to)) => (to - from).dot(self.direction),
                    _ => 0.0,
                }
            }
            Reading::Vertical(per_pixel) => (pointer.start[1] - pointer.now[1]) * per_pixel,
        }
    }

    /// The snap step of a length at the pivot (`length_step`).
    pub fn step(&self, unit: Unit, scale: f32, fine: bool) -> f64 {
        length_step(&self.camera, self.viewport, self.pivot, unit, scale, fine)
    }
}

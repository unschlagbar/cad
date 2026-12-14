//! What the modal tools (`G`, `R`, `S`, the extrude) read their value from:
//! a virtual cursor summed from raw motion, a typed number, the modifier
//! keys, and the snap step of a length.

use iron_oxide::ui::parse_number;
use pyronyx::vk::Rect2D;

use crate::{
    math::Vec3,
    render::{OrbitCamera, Unit},
};

/// The characters a value is typed with.
pub const TYPED: &str = "0123456789.,-";
/// Motion and snap steps with Shift count this much.
pub const FINE: f64 = 0.1;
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

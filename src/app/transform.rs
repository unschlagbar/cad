//! The state of a running `G`, `R` or `S`: the tool, its constraint, the
//! virtual cursor summed from raw motion, and a typed value. It turns them
//! into a [`TransformValue`] for the bodies it started with.

use std::f64::consts::{PI, TAU};
use std::fmt::Write;

use iron_oxide::ui::parse_number;
use pyronyx::vk::Rect2D;

use winit::{
    event::{ElementState, KeyEvent},
    event_loop::ActiveEventLoop,
    keyboard::{Key, NamedKey},
};

use super::{
    App,
    modal::{Modal, PointerGrab},
    redraw::RedrawFlags,
};
use crate::{
    doc::{Command, FeatureId, Space, TransformValue, transformed},
    math::{Quat, Transform, Vec3, ray_plane},
    render::{Display, Handle, OrbitCamera, Renderer, Unit},
};

/// The characters a value is typed with.
const TYPED: &str = "0123456789.,-";
/// Motion with Shift counts this much.
const FINE: f64 = 0.1;
/// The move snap step is the smallest power of ten of the display unit at
/// least this long on screen, in logical pixels.
const SNAP_PIXELS: f64 = 12.0;
const SNAP_ANGLE: f64 = 15.0;
const SNAP_SCALE: f64 = 0.1;
/// Below this distance from the pivot on screen, in physical pixels, a
/// scale drag has no length to compare against.
const MIN_SCALE_REACH: f64 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Move,
    Rotate,
    Scale,
}

impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Self::Move => "Move",
            Self::Rotate => "Rotate",
            Self::Scale => "Scale",
        }
    }
}

/// An axis constraint: along axis `axis` (0 to 2), or with `plane` in the
/// plane of the other two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Constraint {
    pub axis: usize,
    pub plane: bool,
    pub space: Space,
}

impl Constraint {
    /// The axes the value acts along, as indices.
    fn axes(self) -> impl Iterator<Item = usize> {
        (0..3).filter(move |&i| (i == self.axis) != self.plane)
    }
}

/// The modifier keys as a tool reads them.
#[derive(Clone, Copy, Debug, Default)]
pub struct Keys {
    /// Ctrl: snap to steps.
    pub snap: bool,
    /// Shift: finer steps.
    pub fine: bool,
}

pub struct TransformTool {
    pub tool: Tool,
    pub constraint: Option<Constraint>,
    /// The bodies and their transforms when the tool started.
    start: Vec<(FeatureId, Transform)>,
    pub pivot: Vec3,
    /// The active body's rotation: its axes are the local ones the pointer
    /// is read against.
    frame: Quat,
    /// The view while the tool runs; nothing moves the camera meanwhile.
    camera: OrbitCamera,
    viewport: Rect2D,
    /// The virtual cursor where the tool started and now, physical pixels,
    /// unwrapped: it runs on past the viewport's edges.
    start_cursor: [f64; 2],
    cursor: [f64; 2],
    pivot_screen: Option<[f64; 2]>,
    /// How far the cursor turned around the pivot on screen since the start,
    /// clockwise, turns included.
    turned: f64,
    typed: String,
    /// The value of the last update.
    pub value: TransformValue,
    /// Started by dragging a gizmo handle: releasing the button confirms.
    pub drag: bool,
}

impl TransformTool {
    /// `frame` is the rotation of the active body. `cursor` is in physical pixels.
    pub fn new(
        tool: Tool,
        start: Vec<(FeatureId, Transform)>,
        pivot: Vec3,
        frame: Quat,
        camera: OrbitCamera,
        viewport: Rect2D,
        cursor: [f64; 2],
    ) -> Self {
        let pivot_screen = camera
            .project(viewport, pivot)
            .map(|p| [p.x as f64, p.y as f64]);
        Self {
            tool,
            constraint: None,
            start,
            pivot,
            frame,
            camera,
            viewport,
            start_cursor: cursor,
            cursor,
            pivot_screen,
            turned: 0.0,
            typed: String::new(),
            value: neutral(tool),
            drag: false,
        }
    }

    /// Switches to `tool`, from the start transforms. The constraint stays,
    /// a typed value goes.
    pub fn set_tool(&mut self, tool: Tool) {
        self.tool = tool;
        self.typed.clear();
        self.turned = match (
            self.screen_angle(self.start_cursor),
            self.screen_angle(self.cursor),
        ) {
            (Some(from), Some(to)) => wrap_angle(to - from),
            _ => 0.0,
        };
    }

    /// Constrains to `axis`, or with `plane` to the plane without it. The
    /// same key again takes the bodies' own axes, a third time none.
    pub fn constrain(&mut self, axis: usize, plane: bool) {
        let same = |c: &Constraint| c.axis == axis && c.plane == plane;
        self.constraint = match self.constraint {
            Some(c) if same(&c) && c.space == Space::Global => Some(Constraint {
                space: Space::Local,
                ..c
            }),
            Some(c) if same(&c) => None,
            _ => Some(Constraint {
                axis,
                plane,
                space: Space::Global,
            }),
        };
    }

    /// Raw motion of `dx`, `dy` pixels.
    pub fn motion(&mut self, dx: f64, dy: f64, keys: Keys) {
        let scale = if keys.fine { FINE } else { 1.0 };
        let before = self.screen_angle(self.cursor);
        self.cursor = [self.cursor[0] + dx * scale, self.cursor[1] + dy * scale];
        if let (Some(before), Some(after)) = (before, self.screen_angle(self.cursor)) {
            self.turned += wrap_angle(after - before);
        }
    }

    /// Types `c`, one of [`TYPED`], into the value; a minus flips the sign.
    pub fn type_char(&mut self, c: char) {
        match c {
            '-' => match self.typed.strip_prefix('-') {
                Some(rest) => self.typed = rest.to_owned(),
                None => self.typed.insert(0, '-'),
            },
            c => self.typed.push(c),
        }
    }

    pub fn backspace(&mut self) {
        self.typed.pop();
    }

    pub fn typing(&self) -> bool {
        !self.typed.is_empty()
    }

    /// The virtual cursor as drawn: wrapped into the viewport.
    pub fn cursor_on_screen(&self) -> [f64; 2] {
        let v = self.viewport;
        let wrap = |p: f64, start: i32, size: u32| {
            start as f64 + (p - start as f64).rem_euclid(size.max(1) as f64)
        };
        [
            wrap(self.cursor[0], v.offset.x, v.extent.width),
            wrap(self.cursor[1], v.offset.y, v.extent.height),
        ]
    }

    /// The constraint's axes in the world, each with its index.
    pub fn guide_axes(&self) -> impl Iterator<Item = (Vec3, usize)> + '_ {
        self.constraint.into_iter().flat_map(move |c| {
            let frame = c.space.frame(self.frame);
            c.axes().map(move |i| (frame.rotate(Vec3::axis(i)), i))
        })
    }

    /// Computes the value for the current input and stores it. `scale` is
    /// the UI scale factor.
    pub fn update(&mut self, keys: Keys, unit: Unit, scale: f32) {
        let typed = parse_number(&self.typed, &[]);
        self.value = match self.tool {
            Tool::Move => self.move_value(typed, keys, unit, scale),
            Tool::Rotate => self.rotate_value(typed, keys),
            Tool::Scale => self.scale_value(typed, keys),
        };
    }

    /// The bodies' transforms for the stored value.
    pub fn command(&self) -> Command {
        transformed(&self.start, self.pivot, self.value, self.space())
    }

    /// The bodies and their transforms when the tool started.
    pub fn start(&self) -> &[(FeatureId, Transform)] {
        &self.start
    }

    /// The axes the value is in.
    pub fn space(&self) -> Space {
        self.constraint.map_or(Space::Global, |c| c.space)
    }

    fn move_value(&self, typed: Option<f64>, keys: Keys, unit: Unit, scale: f32) -> TransformValue {
        if let Some(typed) = typed {
            // Along the first axis the constraint leaves free, as Blender does.
            let axis = self.constraint.and_then(|c| c.axes().next()).unwrap_or(0);
            return TransformValue::Move(Vec3::axis(axis) * unit.to_mm(typed));
        }
        let forward = self.camera.forward();
        let frame = self.space().frame(self.frame);
        let normal = match self.constraint {
            None => forward,
            Some(c) => {
                let axis = frame.rotate(Vec3::axis(c.axis));
                match c.plane {
                    true => axis,
                    // The plane through the axis that faces the view most.
                    false => forward - axis * forward.dot(axis),
                }
            }
        };
        let world = match (
            self.on_plane(self.start_cursor, normal),
            self.on_plane(self.cursor, normal),
        ) {
            (Some(from), Some(to)) => to - from,
            _ => Vec3::ZERO,
        };
        let mut delta = frame.inverse().rotate(world).to_array();
        if let Some(c) = self.constraint {
            for (i, d) in delta.iter_mut().enumerate() {
                if (i == c.axis) == c.plane {
                    *d = 0.0;
                }
            }
        }
        if keys.snap {
            let length = self
                .camera
                .world_per_pixel(self.viewport.extent.height, self.pivot)
                * SNAP_PIXELS
                * scale as f64;
            let step = unit.to_mm(10f64.powf(unit.length(length).log10().ceil()));
            let step = if keys.fine { step * FINE } else { step };
            delta = delta.map(|d| snap(d, step));
        }
        TransformValue::Move(delta.into())
    }

    fn rotate_value(&self, typed: Option<f64>, keys: Keys) -> TransformValue {
        let forward = self.camera.forward();
        let (axis, world) = match self.constraint {
            Some(c) => {
                let axis = Vec3::axis(c.axis);
                (axis, c.space.frame(self.frame).rotate(axis))
            }
            // Around the view axis, toward the viewer.
            None => (-forward, -forward),
        };
        let angle = match typed {
            Some(degrees) => degrees.to_radians(),
            None => {
                // Screen y runs down, so `turned` is clockwise on screen: a
                // negative turn around an axis that points at the viewer.
                let toward_viewer = world.dot(forward) < 0.0;
                let angle = if toward_viewer {
                    -self.turned
                } else {
                    self.turned
                };
                let step = if keys.fine {
                    SNAP_ANGLE * FINE
                } else {
                    SNAP_ANGLE
                };
                match keys.snap {
                    true => snap(angle, step.to_radians()),
                    false => angle,
                }
            }
        };
        TransformValue::Rotate { axis, angle }
    }

    fn scale_value(&self, typed: Option<f64>, keys: Keys) -> TransformValue {
        let factor = typed.unwrap_or_else(|| {
            let reach = |p: [f64; 2]| {
                let pivot = self.pivot_screen?;
                Some((p[0] - pivot[0]).hypot(p[1] - pivot[1]))
            };
            let factor = match (reach(self.start_cursor), reach(self.cursor)) {
                (Some(from), Some(to)) => to / from.max(MIN_SCALE_REACH),
                _ => 1.0,
            };
            let step = if keys.fine {
                SNAP_SCALE * FINE
            } else {
                SNAP_SCALE
            };
            match keys.snap {
                true => snap(factor, step),
                false => factor,
            }
        });
        let factors = match self.constraint {
            None => [factor; 3],
            Some(c) => std::array::from_fn(|i| match c.axes().any(|a| a == i) {
                true => factor,
                false => 1.0,
            }),
        };
        TransformValue::Scale(factors.into())
    }

    /// Where the ray under `pixel` meets the plane through the pivot with
    /// `normal`; `None` when the plane is edge-on.
    fn on_plane(&self, pixel: [f64; 2], normal: Vec3) -> Option<Vec3> {
        if normal.length() < 1e-6 {
            return None;
        }
        let (origin, direction) = self.camera.ray(self.viewport, pixel)?;
        ray_plane(origin, direction, self.pivot, normal)
    }

    /// The screen angle of `pixel` around the pivot, `None` on top of it.
    fn screen_angle(&self, pixel: [f64; 2]) -> Option<f64> {
        let pivot = self.pivot_screen?;
        let (x, y) = (pixel[0] - pivot[0], pixel[1] - pivot[1]);
        (x.hypot(y) >= 1.0).then(|| y.atan2(x))
    }

    /// Writes the value as typed or as it is, without the tool's name.
    pub fn write_value(&self, out: &mut String, display: &Display) {
        let decimals = display.decimals;
        if self.typing() {
            let suffix = match self.tool {
                Tool::Move => display.unit.symbol(),
                Tool::Rotate => "°",
                Tool::Scale => "×",
            };
            let _ = write!(out, "{}| {suffix}", self.typed);
            return;
        }
        let _ = match self.value {
            TransformValue::Move(delta) => {
                let length = |v: f64| display.unit.length(v);
                let symbol = display.unit.symbol();
                match self.constraint {
                    Some(c) if !c.plane => {
                        let d = delta.to_array()[c.axis];
                        write!(out, "{:.decimals$} {symbol}", length(d))
                    }
                    _ => write!(
                        out,
                        "{:.decimals$}, {:.decimals$}, {:.decimals$} {symbol}",
                        length(delta.x),
                        length(delta.y),
                        length(delta.z)
                    ),
                }
            }
            TransformValue::Rotate { angle, .. } => {
                write!(out, "{:.decimals$}°", angle.to_degrees())
            }
            TransformValue::Scale(factors) => {
                let factor = factors
                    .to_array()
                    .into_iter()
                    .find(|f| *f != 1.0)
                    .unwrap_or(1.0);
                write!(out, "×{:.decimals$}", factor)
            }
        };
    }
}

/// The value that changes nothing.
fn neutral(tool: Tool) -> TransformValue {
    match tool {
        Tool::Move => TransformValue::Move(Vec3::ZERO),
        Tool::Rotate => TransformValue::Rotate {
            axis: Vec3::Z,
            angle: 0.0,
        },
        Tool::Scale => TransformValue::Scale(Vec3::ONE),
    }
}

fn snap(value: f64, step: f64) -> f64 {
    (value / step).round() * step
}

/// `angle` into -π..π.
fn wrap_angle(angle: f64) -> f64 {
    (angle + PI).rem_euclid(TAU) - PI
}

/// The name of axis `i` (0 to 2).
pub fn axis_name(i: usize) -> char {
    ['X', 'Y', 'Z'][i]
}

impl App {
    /// Starts `tool` on the selected bodies at the cursor. A drag on a gizmo
    /// `handle` starts it constrained to the handle's axis, and its release
    /// confirms.
    pub(super) fn start_transform(&mut self, event_loop: &ActiveEventLoop, tool: Tool, handle: Option<Handle>) {
        let mut start: Vec<(FeatureId, Transform)> =
            self.selected_solids().into_iter().filter_map(|id| self.doc.placement(id)).collect();
        start.sort_unstable_by_key(|&(id, _)| id);
        start.dedup_by_key(|&mut (id, _)| id);
        let (Some((pivot, _)), Some(viewport)) = (
            self.selection.bounds(&self.doc, &self.derived),
            self.renderer.as_ref().and_then(Renderer::viewport),
        ) else {
            return;
        };
        if start.is_empty() {
            return;
        }
        let frame = (self.active_solid().and_then(|id| self.doc.placement(id)))
            .map_or(Quat::IDENTITY, |(_, placement)| placement.rotation);
        if self.view.finish() {
            self.redraw.mark(RedrawFlags::CAMERA);
        }
        self.ui.clear_hover();
        self.hover_viewport(None);
        let cursor = [self.cursor.x, self.cursor.y];
        let mut transform = TransformTool::new(tool, start, pivot, frame, self.view.camera, viewport, cursor);
        if let Some(handle) = handle {
            transform.drag = true;
            match handle {
                Handle::X => transform.constrain(0, false),
                Handle::Y => transform.constrain(1, false),
                Handle::Z => transform.constrain(2, false),
                Handle::Center => {}
            }
        }
        let Some(window) = &self.window else {
            return;
        };
        self.modal = Some(Modal::Transform {
            tool: Box::new(transform),
            grab: PointerGrab::start(window, event_loop, self.cursor),
        });
        self.update_transform();
    }

    /// `G`, `R` or `S`: switches a running transform to `tool`, else starts it.
    pub(super) fn transform_key(&mut self, event_loop: &ActiveEventLoop, tool: Tool) {
        match &mut self.modal {
            Some(Modal::Transform { tool: running, .. }) => {
                running.set_tool(tool);
                self.update_transform();
            }
            _ => self.start_transform(event_loop, tool, None),
        }
    }

    /// An axis key during a transform.
    pub(super) fn constrain_transform(&mut self, axis: usize, plane: bool) {
        if let Some(Modal::Transform { tool, .. }) = &mut self.modal {
            tool.constrain(axis, plane);
            self.update_transform();
        }
    }

    /// Raw motion during a transform.
    pub(super) fn move_transform(&mut self, dx: f64, dy: f64) {
        let keys = self.tool_keys();
        if let Some(Modal::Transform { tool, .. }) = &mut self.modal {
            tool.motion(dx, dy, keys);
        }
        self.update_transform();
    }

    /// Previews the running transform for the current input.
    pub(super) fn update_transform(&mut self) {
        let keys = self.tool_keys();
        let Some(Modal::Transform { tool, .. }) = &mut self.modal else {
            return;
        };
        tool.update(keys, self.display.unit, self.ui.scale_factor);
        self.doc.preview(tool.command());
        if self.update_derived(self.doc.mark()) {
            self.redraw.mark(RedrawFlags::GEOMETRY);
        }
        self.redraw.mark(RedrawFlags::TRANSFORMS | RedrawFlags::OVERLAY);
    }

    /// Types a key into a running transform's value: digits, a decimal
    /// point or comma, a minus, and Backspace. Returns whether it was taken;
    /// what is not goes to the shortcuts.
    pub(super) fn type_into_tool(&mut self, key: &KeyEvent) -> bool {
        let Some(Modal::Transform { tool, .. }) = &mut self.modal else {
            return false;
        };
        let typed = match &key.logical_key {
            Key::Named(NamedKey::Backspace) => None,
            Key::Character(text) => match text.chars().collect::<Vec<_>>()[..] {
                [c] if TYPED.contains(c) => Some(c),
                _ => return false,
            },
            _ => return false,
        };
        if key.state == ElementState::Pressed {
            match typed {
                Some(c) => tool.type_char(c),
                None => tool.backspace(),
            }
            self.update_transform();
        }
        true
    }

    /// The modifiers as a running transform reads them.
    fn tool_keys(&self) -> Keys {
        Keys { snap: self.modifiers.control_key(), fine: self.modifiers.shift_key() }
    }
}

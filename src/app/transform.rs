//! The state of a running `G`, `R` or `S`: the tool, its constraint, the
//! virtual cursor summed from raw motion, and a typed value. It turns them
//! into a [`TransformValue`] for the bodies it started with.

use std::f64::consts::{PI, TAU};
use std::fmt::Write;

use pyronyx::vk::Rect2D;

use winit::event_loop::ActiveEventLoop;

use super::{
    App,
    modal::{Modal, PointerGrab},
    redraw::RedrawFlags,
    tool_input::{FINE, Keys, Typed, VirtualCursor, length_step, snap},
};
use crate::{
    doc::{Command, FeatureId, Space, TransformValue, transformed},
    math::{Quat, Transform, Vec3, ray_plane},
    render::{Display, Handle, OrbitCamera, Renderer, Unit},
};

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
    pub pointer: VirtualCursor,
    pivot_screen: Option<[f64; 2]>,
    /// How far the cursor turned around the pivot on screen since the start,
    /// clockwise, turns included.
    turned: f64,
    pub typed: Typed,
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
            pointer: VirtualCursor::new(viewport, cursor),
            pivot_screen,
            turned: 0.0,
            typed: Typed::default(),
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
            self.screen_angle(self.pointer.start),
            self.screen_angle(self.pointer.now),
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
        let before = self.screen_angle(self.pointer.now);
        self.pointer.motion(dx, dy, keys);
        if let (Some(before), Some(after)) = (before, self.screen_angle(self.pointer.now)) {
            self.turned += wrap_angle(after - before);
        }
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
        let typed = self.typed.value();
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
            self.on_plane(self.pointer.start, normal),
            self.on_plane(self.pointer.now, normal),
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
            let step = length_step(&self.camera, self.viewport, self.pivot, unit, scale, keys.fine);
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
            let factor = match (reach(self.pointer.start), reach(self.pointer.now)) {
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
        if self.typed.typing() {
            let suffix = match self.tool {
                Tool::Move => display.unit.symbol(),
                Tool::Rotate => "°",
                Tool::Scale => "×",
            };
            let _ = write!(out, "{}| {suffix}", self.typed.text());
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
}

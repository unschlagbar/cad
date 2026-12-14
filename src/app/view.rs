//! The camera and how it moves: view changes blend over a short animation,
//! and a middle drag over the viewport orbits, pans or zooms.

use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;

use super::{
    App,
    modal::{CameraDrag, Modal, PointerGrab},
    redraw::RedrawFlags,
};
use crate::{
    doc::OriginPlane,
    math::{Transform, Vec3},
    render::{OrbitCamera, Renderer, ViewPreset},
};

/// How long a view change animates.
const VIEW_ANIMATION: Duration = Duration::from_millis(150);
/// Touchpads scroll in pixels, and a zoom drag moves them; this many make
/// one wheel notch.
pub(super) const PIXELS_PER_NOTCH: f64 = 50.0;

/// The camera, and a view change on its way.
pub(super) struct View {
    pub camera: OrbitCamera,
    /// From, to, and when it started.
    animation: Option<(OrbitCamera, OrbitCamera, Instant)>,
    /// The projection chosen outside sketch mode, while a sketch shows its
    /// plane in orthographic.
    pub chosen_orthographic: Option<bool>,
}

impl View {
    pub fn new(camera: OrbitCamera) -> Self {
        Self { camera, animation: None, chosen_orthographic: None }
    }

    /// Where the view is headed: the end of a running animation, else the camera.
    pub fn heading(&self) -> OrbitCamera {
        self.animation.map_or(self.camera, |(_, to, _)| to)
    }

    /// Ends a running animation where it is, for input that moves the camera itself.
    pub fn stop(&mut self) {
        self.animation = None;
    }

    /// Jumps to the end of a running animation; returns whether one ran.
    pub fn finish(&mut self) -> bool {
        match self.animation.take() {
            Some((_, to, _)) => {
                self.camera = to;
                true
            }
            None => false,
        }
    }
}

impl App {
    /// Moves the view to `to`, animated unless the display says otherwise.
    pub(super) fn set_view(&mut self, to: OrbitCamera) {
        self.view.animation = None;
        match self.display.animate {
            true => self.view.animation = Some((self.view.camera, to, Instant::now())),
            false => self.view.camera = to,
        }
        self.redraw.mark(RedrawFlags::CAMERA);
    }

    /// Turns the view to a preset direction around the same centre.
    pub(super) fn look(&mut self, preset: ViewPreset) {
        let mut to = self.view.heading();
        to.look(preset);
        self.set_view(to);
    }

    /// Turns the view toward a sphere and fits it in, from where the view
    /// is headed.
    pub(super) fn frame_view(&mut self, (center, radius): (Vec3, f64)) {
        let mut to = self.view.heading();
        to.frame(center, radius, self.viewport_aspect());
        self.set_view(to);
    }

    /// Moves a running view animation to `now`.
    pub(super) fn animate_view(&mut self, now: Instant) {
        let Some((from, to, start)) = self.view.animation else {
            return;
        };
        let t = (now - start).as_secs_f64() / VIEW_ANIMATION.as_secs_f64();
        self.view.camera = from.blend(&to, t);
        if t >= 1.0 {
            self.view.animation = None;
        }
        self.redraw.mark(RedrawFlags::CAMERA);
    }

    /// The viewport's aspect ratio as last drawn; 1 before the first frame.
    pub(super) fn viewport_aspect(&self) -> f64 {
        let viewport = self.renderer.as_ref().and_then(Renderer::viewport);
        viewport.map_or(1.0, |v| v.extent.width as f64 / v.extent.height as f64)
    }

    /// Where the grid lies: in the plane the view looks straight at, the
    /// sketch's before the origin planes, else on the floor.
    pub(super) fn grid_frame(&self) -> Transform {
        let sketch = self.sketching.as_ref().map(|mode| mode.frame);
        let planes = sketch.into_iter().chain(OriginPlane::ALL.map(OriginPlane::frame));
        let faced = planes.into_iter().find(|frame| self.view.camera.faces(frame.rotation.rotate(Vec3::Z)));
        faced.unwrap_or(OriginPlane::Top.frame())
    }

    /// A middle press on the viewport: starts the camera drag the modifiers choose.
    pub(super) fn start_camera_drag(&mut self, event_loop: &ActiveEventLoop) {
        let drag = if self.modifiers.shift_key() {
            CameraDrag::Pan
        } else if self.modifiers.control_key() {
            CameraDrag::Zoom
        } else {
            let selected = self.selection.bounds(&self.doc, &self.derived);
            CameraDrag::Orbit {
                pivot: selected.map_or(self.view.camera.target, |(center, _)| center),
            }
        };
        self.view.stop();
        self.ui.clear_hover();
        self.hover_viewport(None);
        let Some(window) = &self.window else {
            return;
        };
        self.modal = Some(Modal::Camera {
            drag,
            camera: self.view.camera,
            grab: PointerGrab::start(window, event_loop, self.cursor),
        });
    }

    /// Raw motion during a camera drag.
    pub(super) fn drag_camera(&mut self, drag: CameraDrag, dx: f64, dy: f64) {
        match drag {
            CameraDrag::Orbit { pivot } => self.view.camera.orbit_around(dx, dy, pivot),
            CameraDrag::Pan => {
                let viewport = self.renderer.as_ref().and_then(Renderer::viewport);
                let height = viewport.map_or(1, |v| v.extent.height);
                self.view.camera.pan(dx, dy, height);
            }
            CameraDrag::Zoom => self.view.camera.zoom(-dy / PIXELS_PER_NOTCH),
        }
        self.redraw.mark(RedrawFlags::CAMERA);
    }

    /// A wheel over the viewport: zooms toward what is under the cursor,
    /// else along its ray.
    pub(super) fn wheel_zoom(&mut self, notches: f64) {
        let pixel = [self.cursor.x, self.cursor.y];
        let viewport = self.renderer.as_ref().and_then(Renderer::viewport);
        let point = (self.hover.hit.map(|hit| hit.point))
            .or_else(|| self.view.camera.point_at_target_depth(viewport?, pixel));
        self.view.stop();
        let target = self.view.camera.target;
        self.view.camera.zoom_at(notches, point.unwrap_or(target));
        self.redraw.mark(RedrawFlags::CAMERA);
    }
}

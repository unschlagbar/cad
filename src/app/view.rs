//! The camera and how it moves: view changes blend over a short animation,
//! a middle drag over the viewport orbits, pans or zooms, and the view
//! widget looks along an axis or orbits.

use std::time::{Duration, Instant};

use winit::{dpi::PhysicalPosition, event::MouseButton, event_loop::ActiveEventLoop};

use super::{
    App,
    modal::{CameraDrag, Modal, PointerGrab},
    redraw::RedrawFlags,
};
use crate::{
    doc::OriginPlane,
    math::{Transform, Vec3},
    render::{NavHit, OrbitCamera, Renderer, ViewPreset},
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
    /// The projection chosen before the view looked straight at a plane or
    /// along an axis, in orthographic (`App::look_straight`).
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

    /// Turns the view to a preset direction around the same centre: along
    /// an axis in orthographic, the isometric view in the projection chosen.
    pub(super) fn look(&mut self, preset: ViewPreset) {
        let mut to = self.view.heading();
        to.look(preset);
        match preset {
            ViewPreset::Iso => {
                if let Some(orthographic) = self.view.chosen_orthographic.take() {
                    to.orthographic = orthographic;
                }
                self.set_view(to);
            }
            _ => self.look_straight(to),
        }
    }

    /// Turns the view to `to` in orthographic, as it looks straight at a
    /// plane or along an axis, so what lies across it stays a line; the
    /// projection chosen before comes back with `restore_projection`.
    pub(super) fn look_straight(&mut self, mut to: OrbitCamera) {
        self.view.chosen_orthographic.get_or_insert(to.orthographic);
        to.orthographic = true;
        self.set_view(to);
    }

    /// Brings back the projection chosen before `look_straight`.
    pub(super) fn restore_projection(&mut self) {
        if let Some(orthographic) = self.view.chosen_orthographic.take() {
            let mut to = self.view.heading();
            to.orthographic = orthographic;
            self.set_view(to);
        }
    }

    /// Turns the view to look from `preset`'s side, or from the other side
    /// where the view already looks from it, as a click on the view
    /// widget's ball does.
    pub(super) fn look_along(&mut self, preset: ViewPreset) {
        let heading = self.view.heading();
        let mut to = heading;
        to.look(preset);
        let there = to.forward().dot(heading.forward()) > 1.0 - 1e-6;
        self.look(if there { preset.opposite() } else { preset });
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
            self.orbit()
        };
        self.start_camera_modal(event_loop, drag, MouseButton::Middle, None);
    }

    /// A left press on the view widget: a drag orbits, and a click on a
    /// ball (`click`) looks along it.
    pub(super) fn start_navigator_drag(&mut self, event_loop: &ActiveEventLoop, click: Option<ViewPreset>) {
        let drag = self.orbit();
        self.start_camera_modal(event_loop, drag, MouseButton::Left, click);
    }

    /// What of the view widget lies under `cursor`.
    pub(super) fn navigator_at(&self, cursor: PhysicalPosition<f64>) -> Option<NavHit> {
        self.renderer.as_ref()?.navigator_hit(cursor)
    }

    /// An orbit around the selection's centre, else the view centre.
    fn orbit(&self) -> CameraDrag {
        let selected = self.selection.bounds(&self.doc, &self.derived);
        CameraDrag::Orbit { pivot: selected.map_or(self.view.camera.target, |(center, _)| center) }
    }

    fn start_camera_modal(
        &mut self,
        event_loop: &ActiveEventLoop,
        drag: CameraDrag,
        button: MouseButton,
        click: Option<ViewPreset>,
    ) {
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
            button,
            click,
            moved: 0.0,
        });
    }

    /// Raw motion during a camera drag.
    pub(super) fn drag_camera(&mut self, drag: CameraDrag, dx: f64, dy: f64) {
        match drag {
            CameraDrag::Orbit { pivot } => {
                // Orbiting out of a straight view brings its projection back,
                // except in a sketch, whose plane keeps it.
                if self.sketching.is_none()
                    && let Some(orthographic) = self.view.chosen_orthographic.take()
                {
                    self.view.camera.orthographic = orthographic;
                }
                self.view.camera.orbit_around(dx, dy, pivot);
            }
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

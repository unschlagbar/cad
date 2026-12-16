//! Drawing a frame on `RedrawRequested`: the flags that are dirty decide
//! what the renderer brings up to date, and the frame's stats go to stdout
//! and the budget run.

use std::time::Instant;

use iron_oxide::primitives::Vec2;
use pyronyx::vk;

use super::{
    App, alloc_count,
    frame_stats::FrameSample,
    modal::Modal,
    redraw::RedrawFlags,
    sketching::SketchMode,
    transform::Tool,
    waiting::Waiting,
};
use crate::{
    math::Vec3,
    render::{Highlights, Lost, Renderer, Scene, SceneChanges, ToolGuide},
    sketch::EntityId,
    ui,
};

/// Flags whose frames move the scene under a still cursor.
pub(super) const SCENE_MOVED: RedrawFlags = RedrawFlags::GEOMETRY.union(RedrawFlags::TRANSFORMS).union(RedrawFlags::CAMERA);

impl App {
    pub(super) fn draw(&mut self) {
        if self.renderer.is_none() {
            return;
        }
        let flags = self.redraw.take(&self.ui);
        self.place_gizmo(flags);
        let hover = self.hover_target();
        let selection_box = self.selection_box();
        let (gizmo, tool_guide) = match &self.modal {
            Some(Modal::Transform { tool, .. }) => {
                self.tool_value.clear();
                tool.write_value(&mut self.tool_value, &self.display);
                let mut axes = tool.guide_axes().map(|(direction, i)| (direction, Some(i)));
                let [x, y] = tool.pointer.on_screen();
                let guide = ToolGuide {
                    pivot: tool.pivot,
                    axes: [axes.next(), axes.next()],
                    cursor: Some(Vec2::new(x as f32, y as f32)),
                    to_cursor: tool.tool != Tool::Move,
                    value: &self.tool_value,
                };
                // A tool hides the gizmo.
                (None, Some(guide))
            }
            Some(Modal::Extrude { tool, .. }) => {
                self.tool_value.clear();
                tool.write_value(&mut self.tool_value, &self.display);
                let [x, y] = tool.pointer.on_screen();
                let guide = ToolGuide {
                    pivot: tool.line.pivot,
                    axes: [Some((tool.line.direction, None)), None],
                    cursor: Some(Vec2::new(x as f32, y as f32)),
                    to_cursor: false,
                    value: &self.tool_value,
                };
                (None, Some(guide))
            }
            Some(Modal::Pull { tool, .. }) => {
                self.tool_value.clear();
                tool.write_value(&mut self.tool_value, &self.display);
                let [x, y] = tool.pointer.on_screen();
                let guide = ToolGuide {
                    pivot: tool.line.pivot,
                    axes: [Some((tool.line.direction, None)), None],
                    cursor: Some(Vec2::new(x as f32, y as f32)),
                    to_cursor: false,
                    value: &self.tool_value,
                };
                (None, Some(guide))
            }
            Some(Modal::RevolveAxis(pick)) => (None, pick.hovered.map(line_guide)),
            Some(Modal::Revolve { tool, .. }) => {
                self.tool_value.clear();
                tool.write_value(&mut self.tool_value, self.display.decimals);
                let [x, y] = tool.pointer.on_screen();
                let guide = ToolGuide {
                    pivot: tool.pivot,
                    axes: [Some((tool.direction, None)), None],
                    cursor: Some(Vec2::new(x as f32, y as f32)),
                    to_cursor: tool.turns(),
                    value: &self.tool_value,
                };
                (None, Some(guide))
            }
            _ => match &self.waiting {
                Some(Waiting::Axis { hovered }) => (None, hovered.map(line_guide)),
                _ => (self.gizmo_at.filter(|_| self.sketching.is_none()), None),
            },
        };
        let grid = self.grid_frame();
        let Some(renderer) = &mut self.renderer else {
            return;
        };

        let allocations = alloc_count::allocations();
        let start = Instant::now();

        if flags.contains(RedrawFlags::SURFACE) {
            let extent = vk::Extent2D { width: self.size.width, height: self.size.height };
            if renderer.resize(extent).is_err() {
                return self.renderer_lost(flags);
            }
            self.ui.resize(self.size.into());
        }

        let scene = Scene {
            camera: &self.view.camera,
            doc: &self.doc,
            derived: &self.derived,
            display: &self.display,
            changes: SceneChanges {
                geometry: flags.contains(RedrawFlags::GEOMETRY),
                placement: flags.intersects(RedrawFlags::TRANSFORMS | RedrawFlags::CAMERA),
                highlights: flags.contains(RedrawFlags::SELECTION),
            },
            highlights: Highlights { selection: &self.selection, hover: hover.as_ref() },
            selection_box,
            gizmo,
            tool_guide,
            sketch: self.sketching.as_ref().map(SketchMode::edited),
            grid,
            planes: self.doc.origin_plane_half(),
        };
        let timing = match renderer.draw_frame(&mut self.ui, &scene) {
            Ok(Some(timing)) => timing,
            Ok(None) => {
                // Nothing presented; try again once the surface allows it.
                self.redraw.mark(flags);
                return;
            }
            Err(Lost) => return self.renderer_lost(flags),
        };
        let frame = start.elapsed();
        let allocations = alloc_count::allocations().zip(allocations).map(|(after, before)| after - before);
        if renderer.finish_frame().is_err() {
            return self.renderer_lost(flags);
        }
        if flags.intersects(RedrawFlags::UI | RedrawFlags::SURFACE)
            && let Some(caption) = &self.caption
            && let Some(bar) = ui::title_bar_element(&mut self.ui)
        {
            caption.update(bar);
        }

        let sample = FrameSample {
            ui_update: timing.ui_update,
            frame,
            lead: timing.lead,
            previous_gpu: timing.previous_gpu,
            allocations,
        };
        self.hover.stale |= flags.intersects(SCENE_MOVED);
        self.stats.record(flags, sample);
        if let Some(mut bench) = self.bench.take() {
            bench.frame(flags, &sample, timing.present_id, self);
            self.bench = Some(bench);
        }
        self.collect_shown();
        println!("{}", self.stats.summary());
    }

    /// Moves the gizmo to the selection's centre when the selection or the
    /// bodies changed; only where a transform would move something, so a
    /// region alone has none. A running transform keeps it where it was.
    fn place_gizmo(&mut self, flags: RedrawFlags) {
        let moved = RedrawFlags::SELECTION | RedrawFlags::GEOMETRY | RedrawFlags::TRANSFORMS;
        if flags.intersects(moved) && self.modal.is_none() {
            let movable = !self.selected_solids().is_empty();
            let selected = self.selection.bounds(&self.doc, &self.derived).filter(|_| movable);
            self.gizmo_at = selected.map(|(center, _)| center);
        }
    }

    /// Hands the frames that reached the screen to the stats and the bench.
    pub(super) fn collect_shown(&mut self) {
        let Some(renderer) = &mut self.renderer else {
            return;
        };
        for shown in renderer.drain_shown() {
            self.stats.shown(&shown);
            if let Some(bench) = &mut self.bench {
                bench.shown(&shown);
            }
        }
    }

    /// The GPU device or the surface is gone. The renderer starts over on the
    /// same window, and the frame that failed is drawn again with everything
    /// it needs: the UI's and the scene's draw data lived in the old renderer.
    pub(super) fn renderer_lost(&mut self, flags: RedrawFlags) {
        let start = Instant::now();
        if let Some(mut renderer) = self.renderer.take() {
            renderer.destroy();
        }
        if let Some(window) = &self.window {
            self.renderer = Some(Renderer::create(window, &self.font.images[0]));
        }
        println!("cad: GPU device or surface lost; renderer recreated in {:.1} ms", start.elapsed().as_secs_f64() * 1000.0);
        self.ui.color_changed();
        self.redraw.mark(flags | RedrawFlags::SURFACE | RedrawFlags::GEOMETRY);
    }
}

/// The guide of a line hovered as an axis: the line through its ends.
fn line_guide((_, [a, b]): (EntityId, [Vec3; 2])) -> ToolGuide<'static> {
    ToolGuide { pivot: (a + b) * 0.5, axes: [Some(((b - a).normalize(), None)), None], cursor: None, to_cursor: false, value: "" }
}

//! Why frames are drawn and what they cost, printed to stdout. Not shown in
//! the window: setting the title wakes the event loop, so the display would
//! change the numbers it shows.

use std::{fmt::Write, time::Duration};

use super::redraw::RedrawFlags;
use crate::render::{GpuTime, Shown};

#[derive(Clone, Copy)]
pub struct FrameSample {
    pub ui_update: Duration,
    /// From the start of the redraw to the end of present, including the wait
    /// for the previous frame and for a swapchain image.
    pub frame: Duration,
    /// How long before its refresh the frame started; `None` unpaced.
    pub lead: Option<Duration>,
    /// The GPU's time on the frame drawn before this one.
    pub previous_gpu: Option<GpuTime>,
    pub allocations: Option<u64>,
}

#[derive(Default)]
pub struct FrameStats {
    frames: u64,
    /// Indexed by the bit position of a `RedrawFlags` flag.
    per_flag: [u64; 8],
    /// Frames the system asked for with nothing dirty, e.g. after the window
    /// was uncovered.
    unrequested: u64,
    wakeups: u64,
    last: Option<FrameSample>,
    /// From the end of present until on screen, for the last frame the GPU
    /// reported; reports arrive a frame or more late.
    last_shown_after: Option<Duration>,
    /// The GPU's time on the last frame it finished.
    last_gpu: Option<GpuTime>,
    summary: String,
}

impl FrameStats {
    pub fn wakeup(&mut self) {
        self.wakeups += 1;
    }

    pub fn shown(&mut self, shown: &Shown) {
        self.last_shown_after = Some(shown.after);
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    pub fn wakeups(&self) -> u64 {
        self.wakeups
    }

    pub fn record(&mut self, flags: RedrawFlags, sample: FrameSample) {
        self.frames += 1;
        if flags.is_empty() {
            self.unrequested += 1;
        }
        for flag in flags.iter() {
            self.per_flag[flag.bits().trailing_zeros() as usize] += 1;
        }
        self.last_gpu = sample.previous_gpu.or(self.last_gpu);
        self.last = Some(sample);
    }

    pub fn summary(&mut self) -> &str {
        self.summary.clear();
        let _ = write!(self.summary, "cad | frames {} (", self.frames);
        for (name, flag) in RedrawFlags::all().iter_names() {
            let count = self.per_flag[flag.bits().trailing_zeros() as usize];
            let _ = write!(self.summary, "{} {count}, ", name.to_lowercase());
        }
        let _ = write!(
            self.summary,
            "system {}) | wakeups {}",
            self.unrequested, self.wakeups
        );
        if let Some(last) = &self.last {
            let _ = write!(
                self.summary,
                " | last: ui {:.2} ms, frame {:.2} ms",
                last.ui_update.as_secs_f64() * 1e3,
                last.frame.as_secs_f64() * 1e3,
            );
            if let Some(gpu) = self.last_gpu {
                let _ = write!(
                    self.summary,
                    ", gpu {:.2} ms (scene {:.2} ms)",
                    gpu.frame.as_secs_f64() * 1e3,
                    gpu.scene.as_secs_f64() * 1e3,
                );
            }
            if let Some(lead) = last.lead {
                let _ = write!(self.summary, ", lead {:.2} ms", lead.as_secs_f64() * 1e3);
            }
            if let Some(wait) = self.last_shown_after {
                let _ = write!(
                    self.summary,
                    ", shown after {:.2} ms",
                    wait.as_secs_f64() * 1e3
                );
            }
            if let Some(allocations) = last.allocations {
                let _ = write!(self.summary, ", {allocations} allocs");
            }
        }
        &self.summary
    }
}

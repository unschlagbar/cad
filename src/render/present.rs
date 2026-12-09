//! Presents frames and learns when they reached the screen. With present
//! timing the driver reports each present's first pixel out, read without
//! blocking; with present wait, the frame blocks until its image is shown;
//! otherwise nothing is known.

use std::time::{Duration, Instant};

use iron_oxide::graphics::{PRESENT_TIMING_QUEUE, PresentFeedback, Swapchain, VkBase};
use pyronyx::ext::present_timing::PresentTimingDevice;
use pyronyx::khr::{
    calibrated_timestamps::CalibratedTimestampsDevice, present_wait::PresentWaitDevice,
    swapchain::SwapchainQueue,
};
use pyronyx::vk;

use super::{Lost, check, pacing::Pacer};

/// How long a present-wait blocks at most. A covered window may never show
/// a frame, and must not stall the event loop.
const SHOWN_TIMEOUT: u64 = 100_000_000;
/// Presents whose timing one poll reads at most; later ones wait for the
/// next poll.
const TIMINGS: usize = 8;
/// How often the loop wakes to read reports that are still due. The next
/// frame waits for the report, so this delays it at most.
const POLL_INTERVAL: Duration = Duration::from_millis(1);
/// A present not reported this long after it was made never will be.
const REPORT_TIMEOUT: Duration = Duration::from_millis(100);

/// A frame reached the screen.
#[derive(Clone, Copy, Debug)]
pub struct Shown {
    pub id: u64,
    /// When its first pixel went out; with present wait, when the wait
    /// returned.
    pub at: Instant,
    /// From the end of present to `at`.
    pub after: Duration,
    /// `false` where the GPU cannot tell: `at` is when present returned.
    pub on_screen: bool,
}

/// The time domain present timing reports in.
struct TimeDomain {
    domain: vk::TimeDomainKHR,
    id: u64,
}

pub struct Presenter {
    feedback: PresentFeedback,
    /// The last present's id, counting up across swapchains.
    id: u64,
    /// Presents not yet seen on screen, with when present returned.
    presented: Vec<(u64, Instant)>,
    time_domain: Option<TimeDomain>,
    /// Presents that asked for their timing and were not read yet: each
    /// holds a place in the driver's queue of `PRESENT_TIMING_QUEUE`.
    timing_requests: u32,
    /// `SwapchainTimingPropertiesEXT` changed when this counter does.
    timing_counter: u64,
    timings: Vec<vk::PastPresentationTimingEXT<'static>>,
    stages: Vec<vk::PresentStageTimeEXT>,
    shown: Vec<Shown>,
    pub pacer: Pacer,
}

impl Presenter {
    pub fn new(base: &VkBase) -> Self {
        Self {
            feedback: base.present_feedback,
            id: 0,
            presented: Vec::with_capacity(TIMINGS),
            time_domain: None,
            timing_requests: 0,
            timing_counter: u64::MAX,
            timings: Vec::with_capacity(TIMINGS),
            stages: vec![vk::PresentStageTimeEXT::default(); TIMINGS],
            shown: Vec::with_capacity(TIMINGS),
            pacer: Pacer::default(),
        }
    }

    pub fn last_id(&self) -> u64 {
        self.id
    }

    /// Reads the new swapchain's time domain. Presents of the one it
    /// replaced are never reported.
    pub fn swapchain_recreated(&mut self, base: &VkBase, swapchain: &Swapchain) {
        self.presented.clear();
        self.timing_requests = 0;
        self.timing_counter = u64::MAX;
        if self.feedback != PresentFeedback::Timing {
            return;
        }
        let mut properties = vk::SwapchainTimeDomainPropertiesEXT::default();
        let _ = base
            .device
            .get_swapchain_time_domain_properties(swapchain.inner, &mut properties);
        let count = properties.time_domain_count as usize;
        let mut domains = vec![vk::TimeDomainKHR::default(); count];
        let mut ids = vec![0; count];
        properties.time_domains = domains.as_mut_ptr();
        properties.time_domain_ids = ids.as_mut_ptr();
        let _ = base
            .device
            .get_swapchain_time_domain_properties(swapchain.inner, &mut properties);
        let found = properties.time_domain_count as usize;
        // A host clock first: it is read without asking the swapchain.
        let rank = |domain: vk::TimeDomainKHR| match domain {
            vk::TimeDomainKHR::QueryPerformanceCounter | vk::TimeDomainKHR::ClockMonotonic => 0,
            vk::TimeDomainKHR::SwapchainLocal => 1,
            vk::TimeDomainKHR::PresentStageLocal => 2,
            _ => 3,
        };
        self.time_domain = domains[..found]
            .iter()
            .zip(&ids)
            .filter(|(domain, _)| rank(**domain) < 3)
            .min_by_key(|(domain, _)| rank(**domain))
            .map(|(&domain, &id)| TimeDomain { domain, id });
    }

    /// Presents `image_index` once `wait` is signalled. Errors are the
    /// present's own, for the caller to handle.
    pub fn present(
        &mut self,
        base: &VkBase,
        swapchain: &Swapchain,
        image_index: u32,
        wait: vk::Semaphore,
        start: Instant,
    ) -> Result<(), vk::Error> {
        self.id += 1;
        let id = self.id;
        let present = vk::PresentInfoKHR {
            wait_semaphore_count: 1,
            wait_semaphores: &wait,
            swapchain_count: 1,
            swapchains: &swapchain.inner,
            image_indices: &image_index,
            ..Default::default()
        };
        let mut present_id = vk::PresentIdKHR {
            swapchain_count: 1,
            present_ids: &id,
            ..Default::default()
        };
        let mut present_id2 = vk::PresentId2KHR {
            swapchain_count: 1,
            present_ids: &id,
            ..Default::default()
        };
        let timing_info = vk::PresentTimingInfoEXT {
            time_domain_id: self.time_domain.as_ref().map_or(0, |domain| domain.id),
            present_stage_queries: vk::PresentStageFlagsEXT::ImageFirstPixelOut,
            ..Default::default()
        };
        let mut timings = vk::PresentTimingsInfoEXT {
            swapchain_count: 1,
            timing_infos: &timing_info,
            ..Default::default()
        };
        // With the driver's queue full the frame goes without a report; the
        // pacer copes with frames it never hears of.
        let timed = self.feedback == PresentFeedback::Timing
            && self.time_domain.is_some()
            && self.timing_requests < PRESENT_TIMING_QUEUE;
        let present = match self.feedback {
            PresentFeedback::None => present,
            PresentFeedback::Wait => present.next(&mut present_id),
            PresentFeedback::Timing if timed => present.next(&mut present_id2).next(&mut timings),
            PresentFeedback::Timing => present.next(&mut present_id2),
        };
        base.present_queue.present(&present)?;

        let presented = Instant::now();
        if timed {
            self.timing_requests += 1;
        }
        if self.feedback == PresentFeedback::Wait || timed {
            self.track(id, presented);
            self.pacer.started(id, start);
        } else {
            self.shown.push(Shown {
                id,
                at: presented,
                after: Duration::ZERO,
                on_screen: false,
            });
        }
        Ok(())
    }

    /// Remembers a present until it is reported.
    fn track(&mut self, id: u64, presented: Instant) {
        if self.presented.len() == TIMINGS {
            self.presented.remove(0);
        }
        self.presented.push((id, presented));
    }

    /// Present `id` reached the screen at `at`: reports it, and drops the
    /// presents before it, which never will be.
    fn report(&mut self, id: u64, at: Instant) {
        let Some(index) = self.presented.iter().position(|&(other, _)| other == id) else {
            return;
        };
        let (_, presented) = self.presented[index];
        self.presented.drain(..=index);
        self.shown.push(Shown {
            id,
            at,
            after: at.saturating_duration_since(presented),
            on_screen: true,
        });
    }

    /// With present wait: blocks until the last present is on screen, which
    /// keeps at most one image queued for display.
    pub fn wait_shown(&mut self, base: &VkBase, swapchain: &Swapchain) -> Result<(), Lost> {
        if self.feedback != PresentFeedback::Wait {
            return Ok(());
        }
        let Some(&(id, presented)) = self.presented.last() else {
            return Ok(());
        };
        match base
            .device
            .wait_for_present(swapchain.inner, id, SHOWN_TIMEOUT)
        {
            Ok(()) => {
                let at = Instant::now();
                self.presented.clear();
                self.shown.push(Shown {
                    id,
                    at,
                    after: at - presented,
                    on_screen: true,
                });
            }
            // Out of date: the next frame rebuilds the swapchain anyway.
            Err(vk::Error::Timeout | vk::Error::OutOfDateKHR) => self.presented.clear(),
            Err(e) => check(Err(e), "wait_for_present")?,
        }
        Ok(())
    }

    /// With present timing: reads the presents that reached the screen
    /// since the last poll, and the refresh duration when it changed.
    pub fn poll(&mut self, base: &VkBase, swapchain: &Swapchain) {
        let Some(domain) = &self.time_domain else {
            return;
        };
        let device = &base.device;
        self.timings.clear();
        for stage in self.stages.chunks_exact_mut(1) {
            self.timings.push(vk::PastPresentationTimingEXT {
                present_stage_count: 1,
                present_stages: stage.as_mut_ptr(),
                ..Default::default()
            });
        }
        // Without partial results a report is read once, complete; with them
        // NVIDIA (621.47) can hand out an incomplete one and never the rest.
        let info = vk::PastPresentationTimingInfoEXT {
            swapchain: swapchain.inner,
            ..Default::default()
        };
        let mut properties = vk::PastPresentationTimingPropertiesEXT {
            presentation_timing_count: TIMINGS as u32,
            presentation_timings: self.timings.as_mut_ptr(),
            ..Default::default()
        };
        // Incomplete: more are ready than fit; the next poll reads them.
        match device.get_past_presentation_timing(&info, &mut properties) {
            Ok(()) | Err(vk::Error::Incomplete) => {}
            Err(_) => return,
        }

        if properties.timing_properties_counter != self.timing_counter {
            self.timing_counter = properties.timing_properties_counter;
            let mut timing = vk::SwapchainTimingPropertiesEXT::default();
            let refresh = device
                .get_swapchain_timing_properties(swapchain.inner, &mut timing)
                .ok()
                // A fixed rate has an interval equal to its duration.
                .filter(|_| {
                    timing.refresh_duration > 0
                        && timing.refresh_interval == timing.refresh_duration
                })
                .map(|_| Duration::from_nanos(timing.refresh_duration));
            self.pacer.set_reported_refresh(refresh);
        }

        let count = properties.presentation_timing_count as usize;
        self.timing_requests = self.timing_requests.saturating_sub(count as u32);
        if count == 0 {
            return;
        }
        let Some((now_domain, now)) = Self::now(base, swapchain, domain) else {
            return;
        };
        for index in 0..count {
            let timing = &self.timings[index];
            let id = timing.present_id;
            let first_pixel_out = (timing.present_stage_count > 0)
                .then(|| unsafe { *timing.present_stages })
                .filter(|stage| stage.stage == vk::PresentStageFlagsEXT::ImageFirstPixelOut);
            let Some(stage) = first_pixel_out else {
                continue;
            };
            let at = if stage.time <= now_domain {
                now - Duration::from_nanos(now_domain - stage.time)
            } else {
                now + Duration::from_nanos(stage.time - now_domain)
            };
            if self.presented.iter().any(|&(other, _)| other == id) {
                self.pacer.shown(id, at);
                self.report(id, at);
            }
        }
    }

    /// The time domain's current time, read together with `Instant::now`.
    fn now(base: &VkBase, swapchain: &Swapchain, domain: &TimeDomain) -> Option<(u64, Instant)> {
        let swapchain_info = vk::SwapchainCalibratedTimestampInfoEXT {
            swapchain: swapchain.inner,
            present_stage: vk::PresentStageFlagsEXT::ImageFirstPixelOut,
            time_domain_id: domain.id,
            ..Default::default()
        };
        let mut info = vk::CalibratedTimestampInfoKHR {
            time_domain: domain.domain,
            ..Default::default()
        };
        if matches!(
            domain.domain,
            vk::TimeDomainKHR::SwapchainLocal | vk::TimeDomainKHR::PresentStageLocal
        ) {
            info.next = (&raw const swapchain_info).cast();
        }
        let mut timestamp = [0];
        base.device
            .get_calibrated_timestamps(&[info], &mut timestamp)
            .ok()?;
        Some((timestamp[0], Instant::now()))
    }

    /// When the loop has to wake to read reports still due; `None` when
    /// every present is reported. Reports arrive only when asked for.
    pub fn poll_deadline(&mut self, now: Instant) -> Option<Instant> {
        if self.time_domain.is_none() {
            return None;
        }
        self.presented
            .retain(|&(_, presented)| now.saturating_duration_since(presented) < REPORT_TIMEOUT);
        self.presented.first()?;
        // No report comes before its frame's refresh.
        let first_due = self.pacer.first_target().unwrap_or(now);
        Some(first_due.max(now) + POLL_INTERVAL)
    }

    /// The frames that reached the screen since the last call.
    pub fn drain_shown(&mut self) -> std::vec::Drain<'_, Shown> {
        self.shown.drain(..)
    }
}

//! When to start the next frame. Each frame aims for its own refresh and
//! starts `lead` before it: as late as it can and still make it, so it shows
//! the newest input. Where the way to the screen takes longer than a
//! refresh, several frames overlap, each started just in time for its own
//! refresh; a frame never aims for a refresh another one already has, so
//! none queue behind each other.
//!
//! The refresh grid comes from when frames reached the screen (present
//! timing). `lead` adapts to where frames land: a frame shows at the first
//! refresh after it is ready, so one that shows a refresh early proves
//! `lead` that much too long, one that misses its refresh raises it, and
//! frames that make theirs lower it slowly to find the shortest that works.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// A grid older than this is not trusted to predict the next refresh.
const ANCHOR_AGE: Duration = Duration::from_millis(500);
/// How late a start may be and still count as on time: the loop's wakeup
/// and the redraw request take this long at most.
const START_TOLERANCE: Duration = Duration::from_micros(500);
/// A frame not reported on screen after this never will be (a covered
/// window).
const REPORT_TIMEOUT: Duration = Duration::from_millis(100);
/// Frames between start and screen at most.
const IN_FLIGHT: usize = 4;
/// Intervals between frames on screen that the refresh is learned from.
const INTERVALS: usize = 32;
/// A miss raises `lead` by at least this part of a refresh.
const MISS_STEP: u32 = 8;
/// Every frame on time lowers `lead` by this part of a refresh while it is
/// far above the last miss...
const FAST_STEP: u32 = 256;
/// ...and by this part near it: about one miss in 256 frames.
const SLOW_STEP: u32 = 2048;

pub struct Pacer {
    /// The refresh duration the swapchain reports. Not trusted alone: with
    /// several monitors it can be another monitor's.
    reported_refresh: Option<Duration>,
    /// The refresh duration in use.
    refresh: Option<Duration>,
    /// When the last frame's first pixel went out: a point on the grid.
    anchor: Option<Instant>,
    /// Time from a frame's start to its first pixel out.
    lead: Duration,
    /// The `lead` a frame last missed with: the edge `lead` probes towards.
    edge: Option<Duration>,
    in_flight: VecDeque<Pending>,
    /// Recent intervals between consecutive frames on screen.
    intervals: VecDeque<Duration>,
}

#[derive(Clone, Copy)]
struct Pending {
    id: u64,
    start: Instant,
    /// The refresh the frame aims for.
    target: Instant,
    /// The refresh duration `target` was found with.
    refresh: Duration,
    /// The frame started on time, so whether it makes `target` tells
    /// whether `lead` suffices.
    on_time: bool,
    /// Another frame was in flight when it started: the two are on screen
    /// a refresh apart unless one missed.
    follows: bool,
}

impl Default for Pacer {
    fn default() -> Self {
        Self {
            reported_refresh: None,
            refresh: None,
            anchor: None,
            lead: Duration::ZERO,
            edge: None,
            in_flight: VecDeque::with_capacity(IN_FLIGHT),
            intervals: VecDeque::with_capacity(INTERVALS),
        }
    }
}

impl Pacer {
    /// The refresh duration the swapchain reports; `None` while unknown or
    /// variable.
    pub fn set_reported_refresh(&mut self, refresh: Option<Duration>) {
        if self.reported_refresh != refresh {
            self.reported_refresh = refresh;
            self.intervals.clear();
            self.set_refresh(refresh);
        }
    }

    fn set_refresh(&mut self, refresh: Option<Duration>) {
        if self.refresh.is_none() {
            // Starting a refresh ahead suits a short frame; `lead` learns
            // from there.
            self.lead = refresh.unwrap_or_default();
        }
        self.refresh = refresh;
    }

    /// The refresh duration in use.
    pub fn refresh(&self) -> Option<Duration> {
        self.refresh
    }

    /// The refresh the oldest frame in flight aims for; `None` if it started
    /// without a grid or none is in flight.
    pub fn first_target(&self) -> Option<Instant> {
        self.in_flight
            .front()
            .filter(|frame| frame.refresh > Duration::ZERO)
            .map(|frame| frame.target)
    }

    /// How long before its refresh a frame starts; `None` without a grid.
    pub fn lead(&self, now: Instant) -> Option<Duration> {
        self.grid(now).map(|_| self.lead)
    }

    /// The refresh grid, if it can predict refreshes after `now`.
    fn grid(&self, now: Instant) -> Option<(Instant, Duration)> {
        let refresh = self.refresh?;
        let anchor = self.anchor?;
        (now.saturating_duration_since(anchor) < ANCHOR_AGE).then_some((anchor, refresh))
    }

    /// The first refresh at or after `at`.
    fn refresh_after(anchor: Instant, refresh: Duration, at: Instant) -> Instant {
        let cycles = at
            .saturating_duration_since(anchor)
            .as_nanos()
            .div_ceil(refresh.as_nanos());
        anchor + refresh * cycles as u32
    }

    /// Frames still on their way, dropping those that will never be
    /// reported.
    fn prune(&mut self, now: Instant) {
        self.in_flight
            .retain(|frame| now.saturating_duration_since(frame.start) < REPORT_TIMEOUT);
    }

    /// The refresh a frame starting at `at` aims for: the first one `lead`
    /// after it that no frame in flight has. A start up to a quarter refresh
    /// late, such as a wakeup after the planned start, aims for the same
    /// refresh as an exact one.
    fn target(&self, anchor: Instant, refresh: Duration, at: Instant) -> Instant {
        let mut earliest = at + self.lead - refresh / 4;
        if let Some(last) = self.in_flight.back() {
            earliest = earliest.max(last.target + refresh / 2);
        }
        Self::refresh_after(anchor, refresh, earliest)
    }

    /// When a frame wanted at `now` should start; `None` while the most
    /// frames are in flight. Without a grid (no reports yet, or the GPU
    /// stopped sending them), at once: the swapchain's queue throttles then.
    pub fn next_start(&mut self, now: Instant) -> Option<Instant> {
        self.prune(now);
        match self.grid(now) {
            Some(_) if self.in_flight.len() == IN_FLIGHT => None,
            Some((anchor, refresh)) => {
                Some((self.target(anchor, refresh, now) - self.lead).max(now))
            }
            None => Some(now),
        }
    }

    /// A frame with present id `id` started at `start`.
    pub fn started(&mut self, id: u64, start: Instant) {
        self.prune(start);
        if self.in_flight.len() == IN_FLIGHT {
            self.in_flight.pop_front();
        }
        let follows = !self.in_flight.is_empty();
        let Some((anchor, refresh)) = self.grid(start) else {
            // Without a grid there is no refresh to aim for, and nothing to
            // learn from the frame but the grid itself.
            self.in_flight.push_back(Pending {
                id,
                start,
                target: start,
                refresh: Duration::ZERO,
                on_time: false,
                follows,
            });
            return;
        };
        let target = self.target(anchor, refresh, start);
        let on_time = start <= target - self.lead + START_TOLERANCE;
        self.in_flight.push_back(Pending {
            id,
            start,
            target,
            refresh,
            on_time,
            follows,
        });
    }

    /// Frame `id`'s first pixel went out at `at`.
    pub fn shown(&mut self, id: u64, at: Instant) {
        let previous = self.anchor.replace(at);
        while let Some(frame) = self.in_flight.front().copied() {
            if frame.id > id {
                break;
            }
            self.in_flight.pop_front();
            if frame.id != id {
                continue;
            }
            if frame.follows
                && let Some(previous) = previous
                && at > previous
            {
                self.learn_refresh(at - previous);
            }
            // A frame aimed on another grid says nothing about `lead`.
            if frame.on_time && self.refresh == Some(frame.refresh) {
                self.adapt(frame, at, frame.refresh);
            }
        }
    }

    fn adapt(&mut self, frame: Pending, at: Instant, refresh: Duration) {
        if at + refresh / 2 < frame.target {
            // Early: it was ready a refresh or more before it had to be.
            self.lead = at.saturating_duration_since(frame.start);
        } else if at > frame.target + refresh / 2 {
            // It needed at least its time to the screen less the refresh it
            // waited for.
            let needed = (at - frame.start).saturating_sub(refresh);
            self.edge = Some(self.lead);
            self.lead = (self.lead + refresh / MISS_STEP)
                .max(needed)
                .min(REPORT_TIMEOUT / 2);
        } else {
            // In a steady stream a frame ready early still waits for its
            // refresh, behind the frame before; only probing finds the edge.
            let step = match self.edge {
                Some(edge) if self.lead <= edge + refresh / MISS_STEP => refresh / SLOW_STEP,
                _ => refresh / FAST_STEP,
            };
            self.lead = self.lead.saturating_sub(step);
            // Below the last miss and still on time: that edge is gone.
            if self.edge.is_some_and(|edge| self.lead < edge) {
                self.edge = None;
            }
        }
    }

    /// Frames never reach the screen closer together than a refresh, so
    /// the shortest recent interval is one; it overrides a reported refresh
    /// that is shorter.
    fn learn_refresh(&mut self, interval: Duration) {
        if self.intervals.len() == INTERVALS {
            self.intervals.pop_front();
        }
        self.intervals.push_back(interval);
        if self.intervals.len() < INTERVALS / 4 {
            return;
        }
        let shortest = self.intervals.iter().copied().min().unwrap_or_default();
        let reported = self.reported_refresh.unwrap_or_default();
        // Below 5 % off, the difference is the reports' jitter.
        let refresh = if shortest > reported + reported / 20 {
            shortest
        } else {
            reported
        };
        self.set_refresh(Some(refresh));
    }
}

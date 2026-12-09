use std::time::{Duration, Instant};

use crate::render::pacing::Pacer;

fn ms(ms: f64) -> Duration {
    Duration::from_secs_f64(ms / 1000.0)
}

/// A pacer with a 10 ms refresh whose first frame, started at `t0`,
/// reached the screen at `t0 + 15 ms`: the grid runs through 15, 25, 35...
fn paced(t0: Instant) -> Pacer {
    let mut pacer = Pacer::default();
    pacer.set_reported_refresh(Some(ms(10.0)));
    assert_eq!(pacer.next_start(t0), Some(t0), "no grid yet: at once");
    pacer.started(1, t0);
    pacer.shown(1, t0 + ms(15.0));
    pacer
}

#[test]
fn starts_lead_before_the_refresh() {
    let t0 = Instant::now();
    let mut pacer = paced(t0);
    // Lead starts at one refresh: from 18 the refresh at 35 is the first
    // with time for it, so the frame starts at 25.
    assert_eq!(pacer.next_start(t0 + ms(18.0)), Some(t0 + ms(25.0)));
    // A wakeup a little late still aims for the same refresh, at once.
    assert_eq!(pacer.next_start(t0 + ms(26.0)), Some(t0 + ms(26.0)));
}

#[test]
fn frames_never_share_a_refresh() {
    let t0 = Instant::now();
    let mut pacer = paced(t0);
    pacer.started(2, t0 + ms(25.0));
    assert_eq!(pacer.first_target(), Some(t0 + ms(35.0)));
    // The next frame aims for 45, not 35 again.
    assert_eq!(pacer.next_start(t0 + ms(25.5)), Some(t0 + ms(35.0)));
}

#[test]
fn a_miss_raises_lead() {
    let t0 = Instant::now();
    let mut pacer = paced(t0);
    pacer.started(2, t0 + ms(25.0));
    pacer.shown(2, t0 + ms(45.0));
    assert_eq!(pacer.lead(t0 + ms(45.0)), Some(ms(11.25)));
}

#[test]
fn an_early_frame_lowers_lead_to_its_time() {
    let t0 = Instant::now();
    let mut pacer = paced(t0);
    pacer.started(2, t0 + ms(25.0));
    pacer.shown(2, t0 + ms(28.0));
    assert_eq!(pacer.lead(t0 + ms(28.0)), Some(ms(3.0)));
}

#[test]
fn a_frame_on_time_lowers_lead_slightly() {
    let t0 = Instant::now();
    let mut pacer = paced(t0);
    pacer.started(2, t0 + ms(25.0));
    pacer.shown(2, t0 + ms(35.0));
    assert_eq!(pacer.lead(t0 + ms(35.0)), Some(ms(10.0) - ms(10.0) / 256));
}

#[test]
fn learns_a_longer_refresh_from_a_stream() {
    let t0 = Instant::now();
    let mut pacer = Pacer::default();
    pacer.set_reported_refresh(Some(ms(5.0)));
    // Two frames in flight at a time, on screen 7 ms apart.
    pacer.started(1, t0);
    for i in 1..=12 {
        pacer.started(i + 1, t0 + ms(7.0 * i as f64));
        pacer.shown(i, t0 + ms(20.0 + 7.0 * i as f64));
    }
    assert_eq!(pacer.refresh(), Some(ms(7.0)));
}

#[test]
fn sparse_frames_teach_no_refresh() {
    let t0 = Instant::now();
    let mut pacer = Pacer::default();
    pacer.set_reported_refresh(Some(ms(5.0)));
    // One frame at a time, 50 ms apart, as when the UI changes now and then.
    for i in 0..12 {
        let start = t0 + ms(50.0 * i as f64);
        pacer.started(i, start);
        pacer.shown(i, start + ms(20.0));
    }
    assert_eq!(pacer.refresh(), Some(ms(5.0)));
}

#[test]
fn waits_while_frames_are_in_flight_until_they_time_out() {
    let t0 = Instant::now();
    let mut pacer = paced(t0);
    for i in 0..4 {
        pacer.started(2 + i, t0 + ms(16.0 + i as f64));
    }
    assert_eq!(pacer.next_start(t0 + ms(20.0)), None);
    // Never reported: after the timeout they no longer hold frames back.
    assert!(pacer.next_start(t0 + ms(130.0)).is_some());
}

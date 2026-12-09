//! The GPU's time on each frame, from timestamps around its passes. With one
//! frame in flight, the last frame's timestamps are ready once the fence is
//! signalled, so reading them never waits.

use std::time::Duration;

use iron_oxide::graphics::VkBase;
use pyronyx::vk::{self, CommandBuffer, PipelineStageFlags, QueryPool};

/// Where the GPU spent a frame's time.
#[derive(Clone, Copy, Debug)]
pub struct GpuTime {
    /// The scene pass, or the barrier that replaces it.
    pub scene: Duration,
    /// The whole command buffer: the scene, then the UI.
    pub frame: Duration,
}

const START: u32 = 0;
const SCENE_DONE: u32 = 1;
const END: u32 = 2;
const QUERIES: u32 = 3;

pub struct GpuTimer {
    pool: QueryPool,
    /// Nanoseconds per timestamp tick.
    period: f64,
    /// The bits of a timestamp the graphics queue writes.
    valid: u64,
    /// Whether the last recorded frame wrote the queries.
    recorded: bool,
}

impl GpuTimer {
    /// `None` if the graphics queue writes no timestamps.
    pub fn new(base: &VkBase) -> Option<Self> {
        let bits = base.physical_device.get_queue_family_properties()
            [base.graphics_family as usize]
            .timestamp_valid_bits;
        if bits == 0 {
            return None;
        }
        let period = base
            .physical_device
            .get_properties()
            .limits
            .timestamp_period as f64;
        let pool = base
            .device
            .create_query_pool(
                &vk::QueryPoolCreateInfo {
                    query_type: vk::QueryType::Timestamp,
                    query_count: QUERIES,
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        Some(Self {
            pool,
            period,
            valid: if bits >= 64 {
                u64::MAX
            } else {
                (1 << bits) - 1
            },
            recorded: false,
        })
    }

    /// The last recorded frame's time. Call after its fence was signalled.
    pub fn read(&mut self, base: &VkBase) -> Option<GpuTime> {
        if !std::mem::take(&mut self.recorded) {
            return None;
        }
        let mut bytes = [0; QUERIES as usize * 8];
        // Without `Wait`: a frame that never ran (its submit failed) gives
        // `NotReady`, not a hang.
        base.device
            .get_query_pool_results(
                self.pool,
                0,
                QUERIES,
                &mut bytes,
                8,
                vk::QueryResultFlags::Type64,
            )
            .ok()?;
        let tick = |query: u32| {
            let at = query as usize * 8;
            u64::from_ne_bytes(bytes[at..at + 8].try_into().unwrap()) & self.valid
        };
        let span = |from: u32, to: u32| {
            let ticks = tick(to).wrapping_sub(tick(from)) & self.valid;
            Duration::from_nanos((ticks as f64 * self.period) as u64)
        };
        Some(GpuTime {
            scene: span(START, SCENE_DONE),
            frame: span(START, END),
        })
    }

    /// Starts a frame's command buffer, outside any render pass.
    pub fn start(&mut self, cmd: CommandBuffer) {
        cmd.reset_query_pool(self.pool, 0, QUERIES);
        cmd.write_timestamp(PipelineStageFlags::TopOfPipe, self.pool, START);
        self.recorded = true;
    }

    /// After the scene pass, outside any render pass.
    pub fn scene_done(&self, cmd: CommandBuffer) {
        cmd.write_timestamp(PipelineStageFlags::BottomOfPipe, self.pool, SCENE_DONE);
    }

    /// Ends a frame's command buffer, outside any render pass.
    pub fn end(&self, cmd: CommandBuffer) {
        cmd.write_timestamp(PipelineStageFlags::BottomOfPipe, self.pool, END);
    }

    pub fn destroy(&self, device: &vk::Device) {
        device.destroy_query_pool(self.pool, None);
    }
}

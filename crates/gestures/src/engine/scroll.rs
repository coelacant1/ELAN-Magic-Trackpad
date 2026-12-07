//! Wheel and pan output, with coasting after a fast scroll.

use libm::powf;

use super::two_finger::Mode;
use super::xy::Xy;
use super::{Engine, LIFT_SETTLE_US, US_PER_S};

const SCROLL_TICKS_PER_MM: f32 = 0.30;
const MOMENTUM_START_MM_PER_S: f32 = 100.0;
const MOMENTUM_STOP_MM_PER_S: f32 = 25.0;
/// Multiplies the coasting velocity once per `MOMENTUM_DECAY_PERIOD_S`.
const MOMENTUM_DECAY: f32 = 0.975;
const MOMENTUM_DECAY_PERIOD_S: f32 = 0.01;
const COAST_INTERVAL_US: u64 = 10_000;

#[derive(Default)]
pub(super) struct Momentum {
    /// Holds a fast scroll's velocity and end time until every finger lifts.
    pending: Option<(Xy, u64)>,
    coasting_mm_per_s: Option<Xy>,
    last_coast_at_us: u64,
}

impl Momentum {
    pub fn stop(&mut self) {
        self.pending = None;
        self.coasting_mm_per_s = None;
    }
}

impl Engine {
    pub(super) fn scroll_by(&mut self, mm: Xy) {
        let wheel_mm = if self.config.scroll_invert_y {
            mm.y
        } else {
            -mm.y
        };
        let pan_mm = if self.config.scroll_invert_x {
            -mm.x
        } else {
            mm.x
        };
        self.out
            .scroll(wheel_mm * SCROLL_TICKS_PER_MM, pan_mm * SCROLL_TICKS_PER_MM);
    }

    /// Coasts once every finger has lifted soon after a fast scroll.
    pub(super) fn carry_momentum(&mut self, fingers: usize, now_us: u64) {
        let fingers_before = self.prev_active_ids.len();
        let velocity = self.two_finger.scroll_velocity_mm_per_s;
        let was_scrolling = fingers_before == 2 && self.two_finger.mode == Mode::Scroll;
        if was_scrolling && velocity.length() > MOMENTUM_START_MM_PER_S {
            self.momentum.pending = Some((velocity, now_us));
        }
        if fingers > fingers_before {
            self.momentum.pending = None;
        }
        if fingers == 0
            && let Some((velocity, scroll_ended_at_us)) = self.momentum.pending.take()
            && now_us.saturating_sub(scroll_ended_at_us) <= LIFT_SETTLE_US
        {
            self.momentum.coasting_mm_per_s = Some(velocity);
            self.momentum.last_coast_at_us = now_us;
        }
    }

    pub(super) fn coast(&mut self, now_us: u64) {
        let Some(velocity) = self.momentum.coasting_mm_per_s else {
            return;
        };
        let elapsed_us = now_us.saturating_sub(self.momentum.last_coast_at_us);
        if elapsed_us < COAST_INTERVAL_US {
            return;
        }
        let dt_s = elapsed_us as f32 / US_PER_S;
        self.momentum.last_coast_at_us = now_us;
        self.scroll_by(velocity * dt_s);
        let slowed = velocity * powf(MOMENTUM_DECAY, dt_s / MOMENTUM_DECAY_PERIOD_S);
        let still_coasting = slowed.length() >= MOMENTUM_STOP_MM_PER_S;
        self.momentum.coasting_mm_per_s = still_coasting.then_some(slowed);
    }
}

//! Pointer motion and its acceleration.

use libm::fabsf;

use super::Engine;
use super::track::Track;

const POINTER_COUNTS_PER_MM: f32 = 8.0;
const POINTER_SPEED_KEEP: f32 = 0.5;
const POINTER_SPEED_GAIN: f32 = 0.5;
/// Windows "Enhance pointer precision" (SmoothMouseXCurve, YCurve): speed in mm/s, gain.
const ACCELERATION_CURVE: [(f32, f32); 5] = [
    (0.0, 1.0),
    (10.9, 1.0),
    (31.8, 1.33),
    (98.0, 1.97),
    (1016.0, 4.45),
];
const MAX_GAIN: f32 = ACCELERATION_CURVE[ACCELERATION_CURVE.len() - 1].1;
/// Slows the pointer below this speed, as libinput does.
const DECELERATE_BELOW_MM_PER_S: f32 = 7.0;
const DECELERATION_GAIN_PER_MM_PER_S: f32 = 0.1;
const DECELERATION_GAIN_AT_REST: f32 = 0.3;
const MIN_GAIN: f32 = 0.33;

fn acceleration_gain(mm_per_s: f32) -> f32 {
    if mm_per_s < DECELERATE_BELOW_MM_PER_S {
        let gain = DECELERATION_GAIN_PER_MM_PER_S * mm_per_s + DECELERATION_GAIN_AT_REST;
        return gain.max(MIN_GAIN);
    }
    for segment in ACCELERATION_CURVE.windows(2) {
        let ((from_speed, from_gain), (to_speed, to_gain)) = (segment[0], segment[1]);
        if mm_per_s < to_speed {
            let gain_rise =
                (to_gain - from_gain) * (mm_per_s - from_speed) / (to_speed - from_speed);
            return from_gain + gain_rise;
        }
    }
    MAX_GAIN
}

impl Engine {
    /// Follows the fastest finger, so a resting one does not slow it.
    pub(super) fn move_pointer(&mut self, active: &[Track], dt_s: f32, now_us: u64) {
        let step_size = |track: &Track| fabsf(track.step_mm.x) + fabsf(track.step_mm.y);
        let faster = |a: Track, b: Track| if step_size(&b) > step_size(&a) { b } else { a };
        let Some(fastest) = active.iter().copied().reduce(faster) else {
            return;
        };
        let speed = fastest.step_mm.length() / dt_s;
        self.pointer_speed_mm_per_s = if self.pointer_speed_mm_per_s == 0.0 {
            speed
        } else {
            POINTER_SPEED_KEEP * self.pointer_speed_mm_per_s + POINTER_SPEED_GAIN * speed
        };
        if now_us < self.click_freeze_until_us || now_us < self.lift_settle_until_us {
            return;
        }
        let gain = if self.config.acceleration {
            acceleration_gain(self.pointer_speed_mm_per_s)
        } else {
            1.0
        };
        let counts = fastest.step_mm * (POINTER_COUNTS_PER_MM * gain);
        self.out.move_pointer(counts);
    }
}

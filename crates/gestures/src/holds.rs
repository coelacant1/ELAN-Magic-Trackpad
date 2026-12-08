//! Long holds that ask the firmware, not the host, for something.

use touch::Frame;

const ESCAPE_HATCH_FINGERS: usize = 4;
const ESCAPE_HATCH_HOLD_US: u64 = 3_000_000;
const CORNER_HOLD_US: u64 = 5_000_000;
/// Counts this fraction of each side, from each edge, as a corner.
const CORNER_FRACTION: f32 = 0.25;
const CORNERS: usize = 4;

/// Times how long a condition has held without a break.
#[derive(Default)]
struct HoldTimer {
    since_us: Option<u64>,
}

impl HoldTimer {
    fn held_us(&mut self, holding: bool, now_us: u64) -> u64 {
        if !holding {
            self.since_us = None;
            return 0;
        }
        now_us.saturating_sub(*self.since_us.get_or_insert(now_us))
    }
}

/// Click held with four fingers: the way to the bootloader without USB.
#[derive(Default)]
pub struct EscapeHatch {
    timer: HoldTimer,
}

impl EscapeHatch {
    /// Returns true while the hold has lasted long enough.
    pub fn update(&mut self, frame: &Frame, now_us: u64) -> bool {
        let holding = frame.button && frame.fingers().count() >= ESCAPE_HATCH_FINGERS;
        self.timer.held_us(holding, now_us) >= ESCAPE_HATCH_HOLD_US
    }
}

/// One contact resting in each corner is the pairing request.
///
/// Unconfident contacts count, because the pad often flags fingers at its edges as palms.
pub struct CornerHold {
    width_mm: f32,
    height_mm: f32,
    timer: HoldTimer,
    fired: bool,
}

impl CornerHold {
    pub fn new(width_mm: f32, height_mm: f32) -> Self {
        Self {
            width_mm,
            height_mm,
            timer: HoldTimer::default(),
            fired: false,
        }
    }

    /// Returns true once per hold, when it has lasted long enough.
    pub fn update(&mut self, frame: &Frame, now_us: u64) -> bool {
        let holding = self.all_corners_held(frame);
        let due = self.timer.held_us(holding, now_us) >= CORNER_HOLD_US;
        let first = due && !self.fired;
        self.fired = holding && (self.fired || due);
        first
    }

    fn all_corners_held(&self, frame: &Frame) -> bool {
        let mut held = [false; CORNERS];
        for contact in &frame.contacts {
            match self.corner(contact.x_mm, contact.y_mm) {
                Some(corner) => held[corner] = true,
                None => return false,
            }
        }
        frame.contacts.len() == CORNERS && held == [true; CORNERS]
    }

    fn corner(&self, x_mm: f32, y_mm: f32) -> Option<usize> {
        let side = |at_mm: f32, span_mm: f32| {
            if at_mm <= span_mm * CORNER_FRACTION {
                Some(0)
            } else if at_mm >= span_mm * (1.0 - CORNER_FRACTION) {
                Some(1)
            } else {
                None
            }
        };
        Some(side(x_mm, self.width_mm)? + 2 * side(y_mm, self.height_mm)?)
    }
}

//! Synthetic touches in the pad's own report format, for end-to-end tests without a finger.
//!
//! Frame assembly, the personalities, USB or Bluetooth and the host's driver all handle them
//! as real contacts. Fingers lie side by side across the middle of the pad; a swipe moves
//! them left to right.

use core::fmt;

use hid_descriptor::{Field, PtpLayout, ReportKind};

use crate::Extras;
use crate::assembler::SIZE_NOT_MEASURED;

/// Matches the pad's scan interval.
pub const FRAME_INTERVAL_MS: u32 = 8;
/// Advances the scan time (100 us units) by one frame interval.
const SCAN_TIME_PER_FRAME: u16 = 80;
/// Bounds the report buffer (the ELAN touch report is 11 bytes).
const MAX_REPORT_LEN: usize = 64;
const DEFAULT_DURATION_MS: u32 = 800;
const MAX_DURATION_MS: u32 = 10_000;
const SWIPE_START_X: f32 = 0.3;
const SWIPE_SPAN_X: f32 = 0.4;
const FINGER_STEP_X: f32 = 0.04;
const FINGER_BAND_Y: (f32, f32) = (0.3, 0.7);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Motion {
    Hold,
    Swipe,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gesture {
    fingers: u8,
    motion: Motion,
    /// Counts the touching frames; one more frame lifts every finger.
    frames: u16,
}

impl Gesture {
    /// Parses `<fingers> [hold|swipe] [ms]`, for example `3 swipe 800`.
    pub fn parse(args: &str, max_fingers: usize) -> Option<Self> {
        let mut words = args.split_whitespace();
        let fingers = words.next()?.parse::<u8>().ok()?;
        if fingers == 0 || usize::from(fingers) > max_fingers {
            return None;
        }
        let motion = match words.next() {
            None | Some("swipe") => Motion::Swipe,
            Some("hold") => Motion::Hold,
            Some(_) => return None,
        };
        let duration_ms = match words.next() {
            Some(word) => word.parse::<u32>().ok()?,
            None => DEFAULT_DURATION_MS,
        };
        let frames = (duration_ms.min(MAX_DURATION_MS) / FRAME_INTERVAL_MS).max(1) as u16;
        Some(Self {
            fingers,
            motion,
            frames,
        })
    }

    /// Includes the lift frame.
    pub fn frame_count(&self) -> u16 {
        self.frames + 1
    }

    /// Calls `out` with each report (report ID first) of frame `n`, as the pad sends them.
    ///
    /// A single-slot (hybrid) pad gets one finger per report, with the total count in the
    /// first report of the frame.
    pub fn frame(&self, layout: &PtpLayout, extras: &Extras, n: u16, mut out: impl FnMut(&[u8])) {
        let Some(id) = layout.touch_report_id else {
            return;
        };
        let len = layout.report_len(ReportKind::Input, id);
        let mut buf = [0u8; 1 + MAX_REPORT_LEN];
        let Some(report) = buf.get_mut(..=len) else {
            return;
        };
        let is_touching = n < self.frames;
        let contacts = usize::from(self.fingers);
        let slots = layout.fingers.len().max(1);
        for first in (0..contacts).step_by(slots) {
            report.fill(0);
            report[0] = id;
            let data = &mut report[1..];
            let scan_time = n.wrapping_mul(SCAN_TIME_PER_FRAME);
            set(layout.scan_time, data, scan_time.into());
            let count = if first == 0 { contacts } else { 0 };
            set(layout.contact_count, data, count as i32);
            for (contact, finger) in (first..contacts).zip(&layout.fingers) {
                let (x, y) = self.position(contact, n);
                set(finger.tip, data, is_touching.into());
                set(finger.confidence, data, 1);
                set(finger.contact_id, data, contact as i32);
                set_fraction(finger.x, data, x);
                set_fraction(finger.y, data, y);
            }
            set(extras.size, data, SIZE_NOT_MEASURED.into());
            out(report);
        }
    }

    /// Returns x and y as fractions of the pad's width and height.
    fn position(&self, contact: usize, n: u16) -> (f32, f32) {
        let last = self.frames - 1;
        let progress = match self.motion {
            Motion::Swipe if last > 0 => f32::from(n.min(last)) / f32::from(last),
            _ => 0.0,
        };
        let x = SWIPE_START_X + SWIPE_SPAN_X * progress + FINGER_STEP_X * contact as f32;
        let (top, bottom) = FINGER_BAND_Y;
        let rank = (contact as f32 + 1.0) / (f32::from(self.fingers) + 1.0);
        (x, top + (bottom - top) * rank)
    }
}

impl fmt::Display for Gesture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            fingers,
            motion,
            frames,
        } = self;
        write!(f, "{fingers} finger(s), {motion:?}, {frames} frames")
    }
}

fn set(field: Option<Field>, data: &mut [u8], value: i32) {
    if let Some(field) = field {
        field.set(data, value);
    }
}

/// Clamps to the right edge, which a swipe of 9 fingers passes.
fn set_fraction(field: Option<Field>, data: &mut [u8], fraction: f32) {
    if let Some(field) = field {
        let span = field.logical_max.saturating_sub(field.logical_min);
        let from_min = (span as f32 * fraction.min(1.0)) as i32;
        field.set(data, field.logical_min.saturating_add(from_min));
    }
}

//! The time stamped on each report, in milliseconds.
//!
//! The pad's scan time counts 100 us and wraps every 6.5 s. It paces the reports of one touch
//! more evenly than the firmware's clock, which also includes the queue's delay. The
//! firmware's clock covers the gaps the scan time can't.

const TICKS_PER_MS: u64 = 10;
/// Trusts the scan time only between frames closer than this.
const SCAN_TIME_MAX_GAP_MS: u64 = 500;
/// Allows the scan time to lead the firmware's clock by this much.
const SCAN_TIME_SLACK_MS: u64 = 50;

#[derive(Clone, Copy, Default)]
pub(crate) struct Clock {
    ticks_100us: u64,
    last_now_ms: Option<u32>,
    last_scan_time: Option<u16>,
    last_stamp_ms: Option<u64>,
}

impl Clock {
    /// Returns the time for the next report, later than every earlier stamp.
    ///
    /// The value of `now_ms` may wrap. Pass no scan time for a report the pad didn't cause.
    pub(crate) fn advance(&mut self, scan_time_100us: Option<u16>, now_ms: u32) -> u64 {
        match self.last_now_ms {
            None => self.ticks_100us = u64::from(now_ms) * TICKS_PER_MS,
            Some(last) => {
                let elapsed_ms = u64::from(now_ms.wrapping_sub(last));
                self.ticks_100us += self.step(scan_time_100us, elapsed_ms);
            }
        }
        self.last_now_ms = Some(now_ms);
        self.last_scan_time = scan_time_100us;
        let ms = self.ticks_100us / TICKS_PER_MS;
        self.last_stamp_ms.map_or(ms, |last| ms.max(last + 1))
    }

    fn step(&self, scan_time_100us: Option<u16>, elapsed_ms: u64) -> u64 {
        let by_firmware = elapsed_ms * TICKS_PER_MS;
        let (Some(scan_time), Some(last)) = (scan_time_100us, self.last_scan_time) else {
            return by_firmware;
        };
        let by_pad = u64::from(scan_time.wrapping_sub(last));
        let is_plausible = by_pad <= (elapsed_ms + SCAN_TIME_SLACK_MS) * TICKS_PER_MS;
        if elapsed_ms < SCAN_TIME_MAX_GAP_MS && is_plausible {
            by_pad
        } else {
            by_firmware
        }
    }

    /// Records the latest time a report carried.
    pub(crate) fn stamp(&mut self, ms: u64) {
        self.last_stamp_ms = Some(ms);
    }

    /// Stops trusting the scan time until the next frame.
    pub(crate) fn forget_scan_time(&mut self) {
        self.last_scan_time = None;
    }
}

//! Palm detection from an ELAN register, since the pad leaves palms out of its reports.
//!
//! Register 0x030A swings to about -550..-650 while a palm rests on the pad. Fingers keep
//! it within about -80..+200.

use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::digital::Wait;
use embedded_hal_async::i2c::I2c;
use i2c_hid::I2cHid;
use touch::ELAN_VENDOR_ID;

use crate::Link;

const PALM_REGISTER: u16 = 0x030A;
const PALM_THRESHOLD: i16 = -250;
pub(crate) const IDLE_POLL_MS: u32 = 50;
/// Matches the idle poll rate because a report comes every 8 ms.
const REPORTS_PER_POLL: u8 = 7;
/// Keeps the palm flagged about 300 ms after the last low reading.
const HOLD_POLLS: u8 = 6;

pub(crate) struct PalmMonitor {
    hold_polls_left: u8,
    reports_since_poll: u8,
    is_enabled: bool,
}

impl PalmMonitor {
    pub(crate) fn new(vendor_id: u16) -> Self {
        Self {
            hold_polls_left: 0,
            reports_since_poll: 0,
            is_enabled: vendor_id == ELAN_VENDOR_ID,
        }
    }

    /// Returns whether this input report is due a poll.
    pub(crate) fn count_report(&mut self) -> bool {
        self.reports_since_poll = (self.reports_since_poll + 1) % REPORTS_PER_POLL;
        self.reports_since_poll == 0
    }

    pub(crate) async fn poll<I: I2c, P: Wait, D: DelayNs>(
        &mut self,
        pad: &mut I2cHid<I, P, D>,
        link: &Link,
    ) {
        if !self.is_enabled {
            return;
        }
        let mut raw = [0; 2];
        // keep the verdict if the read fails because the next poll retries
        if pad.read_register(PALM_REGISTER, &mut raw).await.is_ok() {
            link.set_palm_detected(self.update(i16::from_le_bytes(raw)));
        }
    }

    /// Returns whether a palm is on the pad after this reading.
    fn update(&mut self, reading: i16) -> bool {
        if reading > PALM_THRESHOLD {
            self.hold_polls_left = self.hold_polls_left.saturating_sub(1);
        } else {
            if self.hold_polls_left == 0 {
                log::debug!("pad: palm detected (0x{PALM_REGISTER:04x} = {reading})");
            }
            self.hold_polls_left = HOLD_POLLS;
        }
        self.hold_polls_left > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palm_is_held_after_the_register_recovers() {
        let mut monitor = PalmMonitor::new(ELAN_VENDOR_ID);
        assert!(!monitor.update(PALM_THRESHOLD + 1));
        assert!(monitor.update(PALM_THRESHOLD));
        let held = (0..HOLD_POLLS).filter(|_| monitor.update(0)).count();
        assert_eq!(held, usize::from(HOLD_POLLS) - 1);
        assert!(!monitor.update(0));
    }

    #[test]
    fn every_seventh_report_polls() {
        let mut monitor = PalmMonitor::new(ELAN_VENDOR_ID);
        let polls = (0..7000).filter(|_| monitor.count_report()).count();
        assert_eq!(polls, 1000);
    }
}

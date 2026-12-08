//! Finds the pad at boot, and keeps looking if none answers.

use core::fmt;
use core::ops::Range;

use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::digital::Wait;
use embedded_hal_async::i2c::I2c;
use i2c_hid::I2cHid;

use crate::{Link, PadInfo, discover, init};

/// Leaves out the addresses the I2C specification reserves.
const ADDRESSES: Range<u8> = 0x08..0x78;
const RETRY_MS: u32 = 1000;
/// Counts the scans before the board starts without a pad.
const SCANS_AT_BOOT: u32 = 2;
const SCANS_PER_STATUS: u32 = 5;

/// The I2C lines as sampled before the bus takes the pins.
pub struct BusState {
    /// Names the clock rate and pull-ups the board chose.
    pub mode: &'static str,
    pub sda_high: bool,
    pub scl_high: bool,
}

impl fmt::Display for BusState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let level = |high| match high {
            true => "high",
            false => "low (unpowered or shorted?)",
        };
        let (sda, scl) = (level(self.sda_high), level(self.scl_high));
        write!(f, "{}, idle SDA {sda} SCL {scl}", self.mode)
    }
}

/// Scans twice; gives the parts back if no pad answers.
pub async fn find<I: I2c, P: Wait, D: DelayNs>(
    mut parts: (I, P, D),
) -> Result<I2cHid<I, P, D>, (I, P, D)> {
    for attempt in 1..=SCANS_AT_BOOT {
        match discover(parts.0, parts.1, parts.2, ADDRESSES).await {
            Ok(pad) => return Ok(pad),
            Err(returned) => {
                log::warn!("pad: no I2C-HID device found (attempt {attempt})");
                parts = returned;
                parts.2.delay_ms(RETRY_MS).await;
            }
        }
    }
    Err(parts)
}

/// Returns once a pad answers; a restart then brings it up.
pub async fn wait_for_pad<I: I2c, P: Wait, D: DelayNs>(mut parts: (I, P, D), bus: &BusState) {
    let mut scans = 0u32;
    loop {
        scans = scans.wrapping_add(1);
        parts.2.delay_ms(RETRY_MS).await;
        match discover(parts.0, parts.1, parts.2, ADDRESSES).await {
            Ok(_) => return,
            Err(returned) => parts = returned,
        }
        if scans.is_multiple_of(SCANS_PER_STATUS) {
            log::warn!("pad: nothing answers on I2C, {bus}");
        }
    }
}

/// Initializes the pad, retrying until it succeeds.
pub async fn init_with_retry<I: I2c, P: Wait, D: DelayNs>(
    pad: &mut I2cHid<I, P, D>,
    link: &Link,
) -> PadInfo {
    loop {
        match init(pad, link).await {
            Ok(info) => {
                log::info!(
                    "pad: touch report {:?}, {} finger slots",
                    info.layout.touch_report_id,
                    info.layout.fingers.len()
                );
                return info;
            }
            Err(e) => {
                log::error!("pad: init failed: {:?}, retrying", e);
                pad.delay_ms(RETRY_MS).await;
            }
        }
    }
}

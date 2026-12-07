//! The Precision Touchpad personality: the pad's own HID interface and a gesture mouse.
//!
//! - Interface 0 carries the pad's report descriptor unchanged. Its feature reports come
//!   from the pad service's cache, so Windows and Linux load their Precision Touchpad
//!   drivers.
//! - Interface 1 is a mouse and keyboard driven by the gesture engine. It serves a host
//!   that never switches the pad into touchpad mode (macOS).
//!
//! Windows and Linux write Input Mode 3 (touchpad) and the personality forwards the pad's
//! reports from then on. macOS sends no feature request at all over USB, which is how the
//! personality detects a Mac. The pad itself always stays in touchpad mode, because the
//! gesture engine needs its contacts whatever the host chose.

#![no_std]

mod lifts;
mod personality;
mod requests;

use bridge_core::HostOs;
use pad_service::{Link, PadInfo};
use usb_support::{DeviceState, MANUFACTURER, PID_CODES_VENDOR_ID};

pub use personality::{PtpPersonality, Resources};
pub use requests::{Observations, Requests};

const PRODUCT_ID: u16 = 0x0001;
const PRODUCT: &str = "XPS Precision Touchpad";
const DEVICE_RELEASE_BCD: u16 = 0x0200;

pub struct Options {
    /// Names the OS learned before a reboot, if any.
    pub host: HostOs,
    /// Reboots as `MacTrackpad` after this long without a feature request.
    pub detect_mac_after_ms: Option<u32>,
    /// Ends the personality with `Outcome::Pair` for a finger held in each corner.
    pub pairing_gesture: bool,
}

/// Borrows what the personality shares with the pad and USB tasks.
#[derive(Clone, Copy)]
pub struct Bridge<'d> {
    pub link: &'d Link,
    pub pad: &'d PadInfo,
    pub device: &'d DeviceState,
}

pub fn usb_config(serial: &'static str) -> embassy_usb::Config<'static> {
    let mut config = usb_support::usb_config(PID_CODES_VENDOR_ID, PRODUCT_ID, serial);
    config.manufacturer = Some(MANUFACTURER);
    config.product = Some(PRODUCT);
    config.device_release = DEVICE_RELEASE_BCD;
    config.supports_remote_wakeup = true;
    config
}

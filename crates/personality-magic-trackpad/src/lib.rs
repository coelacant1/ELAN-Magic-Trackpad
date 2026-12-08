//! The Magic Trackpad personality: presents the pad as an Apple Magic Trackpad 2.
//!
//! macOS then runs its own trackpad driver, so its gestures work unchanged. The device
//! uses Apple's USB IDs (05AC:0265), which limits it to personal use.
//!
//! macOS matches a Magic Trackpad by vendor ID, product ID, interface and usage
//! (`AppleTopCaseDriverV2`), without authentication. The interfaces keep the real device's
//! order:
//!
//! - Interface 0 is device management. It answers the battery poll and refuses every write,
//!   because Bluetooth link keys and firmware updates arrive there.
//! - Interface 1 is the multitouch interface. Its descriptor and feature reports are the
//!   ones VoodooInput serves, and the encoder builds its input reports.
//! - Interface 2 is the Force Touch actuator. The pad has none, so haptic output is
//!   accepted and ignored.
//!
//! A host that never asks for a feature report is not a Mac. The personality then asks to
//! reboot as the Precision Touchpad personality, which works on every host.

#![no_std]

mod clock;
mod descriptors;
mod encoder;
mod features;
mod force;
mod personality;
mod report;
mod requests;
mod shape;

use usb_support::usb_config as base_usb_config;

pub use descriptors::{
    ACTUATOR_REPORT_DESCRIPTOR, BATTERY_REPORT, DEVICE_MANAGEMENT_REPORT_DESCRIPTOR,
    MULTITOUCH_REPORT_DESCRIPTOR,
};
pub use encoder::{Encoder, MAX_REPORTS_PER_FRAME, Reports};
pub use features::{Features, Surface};
pub use personality::{MagicTrackpad, Resources, surface};
pub use report::{MAX_REPORT_LEN, Report};
pub use requests::{Handshake, Requests};

const APPLE_VENDOR_ID: u16 = 0x05AC;
const MAGIC_TRACKPAD_2_PRODUCT_ID: u16 = 0x0265;
const MANUFACTURER: &str = "Apple Inc.";
const PRODUCT: &str = "Magic Trackpad 2";
const DEVICE_RELEASE_BCD: u16 = 0x0855;
const DEFAULT_GIVE_UP_AFTER_MS: u32 = 6000;

pub struct Options {
    /// Reboots as `WindowsPtp` after this long without a feature request.
    pub give_up_after_ms: Option<u32>,
    /// Ends the personality with `Outcome::Pair` for a finger held in each corner.
    pub pairing_gesture: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            give_up_after_ms: Some(DEFAULT_GIVE_UP_AFTER_MS),
            pairing_gesture: false,
        }
    }
}

pub fn usb_config(serial: &'static str) -> embassy_usb::Config<'static> {
    let mut config = base_usb_config(APPLE_VENDOR_ID, MAGIC_TRACKPAD_2_PRODUCT_ID, serial);
    config.manufacturer = Some(MANUFACTURER);
    config.product = Some(PRODUCT);
    config.device_release = DEVICE_RELEASE_BCD;
    config.supports_remote_wakeup = true;
    config
}

//! embassy-usb helpers shared by the personalities.

#![no_std]

mod device_state;
mod mouse_keyboard;
pub mod usb_log;

use embassy_usb::class::hid::{self, RequestHandler};
use pad_service::{Link, PadInfo};

pub use device_state::{DeviceState, DeviceStateHandler};
pub use mouse_keyboard::{MouseKeyboard, MouseKeyboardSink, UsbSink, mouse_keyboard_sink};

/// The pid.codes vendor ID; its products 0x0001 to 0x000F are for testing.
pub const PID_CODES_VENDOR_ID: u16 = 0x1209;
pub const MANUFACTURER: &str = "DellTrackpad DIY";
/// Differs from the personalities' IDs (hosts cache the interface layout).
const CONSOLE_PRODUCT_ID: u16 = 0x0002;
const NO_PAD_PRODUCT: &str = "DellTrackpad (no touchpad)";
const MAX_POWER_MA: u16 = 100;
const CONTROL_PACKET_LEN: u8 = 64;
const HID_POLL_MS: u8 = 1;

/// Borrows what a personality shares with the pad and USB tasks.
#[derive(Clone, Copy)]
pub struct Bridge<'d> {
    pub link: &'d Link,
    pub pad: &'d PadInfo,
    pub device: &'d DeviceState,
}

/// Starts a configuration with the power and packet size every variant uses.
pub fn usb_config(
    vendor_id: u16,
    product_id: u16,
    serial: &'static str,
) -> embassy_usb::Config<'static> {
    let mut config = embassy_usb::Config::new(vendor_id, product_id);
    config.serial_number = Some(serial);
    config.max_power = MAX_POWER_MA;
    config.max_packet_size_0 = CONTROL_PACKET_LEN;
    config
}

/// Configures a device with only the serial console.
pub fn console_usb_config(
    serial: &'static str,
    product: &'static str,
) -> embassy_usb::Config<'static> {
    let mut config = usb_config(PID_CODES_VENDOR_ID, CONSOLE_PRODUCT_ID, serial);
    config.manufacturer = Some(MANUFACTURER);
    config.product = Some(product);
    config
}

pub fn no_pad_usb_config(serial: &'static str) -> embassy_usb::Config<'static> {
    console_usb_config(serial, NO_PAD_PRODUCT)
}

/// Describes a HID interface without boot protocol, polled every millisecond.
pub fn hid_config<'d>(
    report_descriptor: &'d [u8],
    request_handler: Option<&'d mut dyn RequestHandler>,
    max_packet_size: u16,
) -> hid::Config<'d> {
    hid::Config {
        report_descriptor,
        request_handler,
        poll_ms: HID_POLL_MS,
        max_packet_size,
        hid_subclass: hid::HidSubclass::No,
        hid_boot_protocol: hid::HidBootProtocol::None,
    }
}

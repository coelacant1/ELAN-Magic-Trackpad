//! Captures from the XPS 9520 touchpad, shared by the crates' tests.

pub const ELAN_VENDOR_ID: u16 = 0x04F3;

/// The pad's HID report descriptor.
pub fn elan_report_descriptor() -> Vec<u8> {
    let hex = include_str!("elan_report_descriptor.hex");
    let digits: Vec<u8> = hex.bytes().filter(u8::is_ascii_hexdigit).collect();
    let byte = |pair: &[u8]| u8::from_str_radix(str::from_utf8(pair).unwrap(), 16).unwrap();
    digits.chunks(2).map(byte).collect()
}

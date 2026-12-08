//! The mouse and keyboard HID reports that carry the gesture engine's output.

use crate::keys::KeyState;
use gestures::MouseReport;

pub const REPORT_ID_MOUSE: u8 = 1;
pub const REPORT_ID_KEYBOARD: u8 = 2;

// skip: keep one HID item group per line
#[rustfmt::skip]
pub const REPORT_DESCRIPTOR: &[u8] = &[
    // mouse: 5 buttons, X/Y int16 relative, wheel, AC pan
    0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x85, REPORT_ID_MOUSE,
    0x09, 0x01, 0xA1, 0x00,
    0x05, 0x09, 0x19, 0x01, 0x29, 0x05, 0x15, 0x00, 0x25, 0x01, 0x95, 0x05, 0x75, 0x01, 0x81, 0x02,
    0x95, 0x01, 0x75, 0x03, 0x81, 0x03,
    0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x16, 0x01, 0x80, 0x26, 0xFF, 0x7F,
    0x75, 0x10, 0x95, 0x02, 0x81, 0x06,
    0x09, 0x38, 0x15, 0x81, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06,
    0x05, 0x0C, 0x0A, 0x38, 0x02, 0x15, 0x81, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06,
    0xC0, 0xC0,
    // keyboard: modifiers and 6 keys
    0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x85, REPORT_ID_KEYBOARD,
    0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02,
    0x95, 0x01, 0x75, 0x08, 0x81, 0x01,
    0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x26, 0xFF, 0x00,
    0x05, 0x07, 0x19, 0x00, 0x2A, 0xFF, 0x00, 0x81, 0x00,
    0xC0,
];

const REPORT_ID_ITEM: u8 = 0x85;
const ITEM_SIZE_MASK: u8 = 0b11;
const LONG_DATA_LEN: usize = 4;

/// Copies [`REPORT_DESCRIPTOR`] with other report IDs.
///
/// This lets it share a table with the reports of another device.
pub fn report_descriptor_with_ids(mouse: u8, keyboard: u8) -> [u8; REPORT_DESCRIPTOR.len()] {
    let mut descriptor = [0u8; REPORT_DESCRIPTOR.len()];
    descriptor.copy_from_slice(REPORT_DESCRIPTOR);
    let mut at = 0;
    while let Some(&prefix) = descriptor.get(at) {
        if let (REPORT_ID_ITEM, Some(id)) = (prefix, descriptor.get_mut(at + 1)) {
            *id = match *id {
                REPORT_ID_MOUSE => mouse,
                REPORT_ID_KEYBOARD => keyboard,
                other => other,
            };
        }
        let data_len = match prefix & ITEM_SIZE_MASK {
            3 => LONG_DATA_LEN,
            len => usize::from(len),
        };
        at += 1 + data_len;
    }
    descriptor
}

pub fn mouse_report(mouse: &MouseReport) -> [u8; 8] {
    let [x_low, x_high] = mouse.dx.to_le_bytes();
    let [y_low, y_high] = mouse.dy.to_le_bytes();
    let (wheel, pan) = (mouse.wheel as u8, mouse.pan as u8);
    [
        REPORT_ID_MOUSE,
        mouse.buttons,
        x_low,
        x_high,
        y_low,
        y_high,
        wheel,
        pan,
    ]
}

pub fn keyboard_report(keys: &KeyState) -> [u8; 9] {
    [
        REPORT_ID_KEYBOARD,
        keys.modifiers,
        0,
        keys.key,
        0,
        0,
        0,
        0,
        0,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renumbers_only_the_report_ids() {
        let renumbered = report_descriptor_with_ids(0x21, 0x22);
        let changed: heapless::Vec<(u8, u8), 4> = renumbered
            .windows(2)
            .zip(REPORT_DESCRIPTOR.windows(2))
            .filter(|(new, old)| new[1] != old[1])
            .map(|(new, _)| (new[0], new[1]))
            .collect();
        assert_eq!(changed, [(REPORT_ID_ITEM, 0x21), (REPORT_ID_ITEM, 0x22)]);
    }

    #[test]
    fn mouse_report_is_little_endian_and_signed() {
        let mouse = MouseReport {
            buttons: 1,
            dx: -2,
            dy: 0x0102,
            wheel: -1,
            pan: 3,
        };
        assert_eq!(
            mouse_report(&mouse),
            [REPORT_ID_MOUSE, 1, 0xFE, 0xFF, 0x02, 0x01, 0xFF, 3]
        );
    }
}

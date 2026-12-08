//! The bytes of the Magic Trackpad 2 multitouch input report.
//!
//! The format follows Linux `hid-magicmouse.c` and VoodooInput's
//! `VoodooInputSimulatorDevice`.
//!
//! ```text
//! 02 button 00 00 00 00 00 touching 31 time time time | record | record ...
//! ```
//!
//! - `touching` is 3 while a contact or the button is down, and 2 otherwise.
//! - `time` counts milliseconds from bit 3 of byte 9 upward (21 bits). The low 3 bits of
//!   byte 9 hold 4.
//!
//! Each contact adds a 9-byte record. Its first 4 bytes form a little-endian `u32`:
//!
//! | Bits | Field |
//! |---|---|
//! | 0-12 | X, signed: -3678 at the left edge, 3934 at the right |
//! | 13-25 | Y, signed: 2478 at the top edge, -2587 at the bottom (Linux negates it) |
//! | 26-28 | Finger type: 0 undefined, 1 thumb, 2 to 5 index to little, 6 palm |
//! | 29-31 | State: 3 start, 4 active, 7 stop |
//!
//! The remaining bytes are the major axis, the minor axis, the size and the pressure. The last
//! byte holds the identifier (bits 0-3) and the orientation (bits 5-7). Captures and
//! VoodooInput send orientation 4, which is pi / 2.

use touch::MAX_FINGERS;

use crate::shape::Shape;

const REPORT_ID: u8 = 0x02;
const HEADER_LEN: usize = 12;
const RECORD_LEN: usize = 9;
/// Fits a stop per earlier contact and a start per new one.
const MAX_RECORDS: usize = 2 * MAX_FINGERS;
pub const MAX_REPORT_LEN: usize = HEADER_LEN + RECORD_LEN * MAX_RECORDS;

const TOUCHING: u8 = 0x03;
const NOT_TOUCHING: u8 = 0x02;
/// Byte 8 of every captured header.
const HEADER_CONSTANT: u8 = 0x31;
const TIMESTAMP_AT: usize = 9;
const TIMESTAMP_SHIFT: u32 = 3;
const TIMESTAMP_LOW_BITS: u32 = 4;

const COORDINATE_MASK: u32 = 0x1FFF;
const Y_SHIFT: u32 = 13;
const FINGER_TYPE_SHIFT: u32 = 26;
const STATE_SHIFT: u32 = 29;
const THREE_BITS: u32 = 7;
/// Locates the first record's byte with the type and state.
const FIRST_TYPE_AND_STATE_AT: usize = HEADER_LEN + 3;
const Y_TOP_BITS: u8 = 0x03;
const IDENTIFIER_MASK: u8 = 0x0F;
const ORIENTATION: u8 = 4;
const ORIENTATION_SHIFT: u8 = 5;

const LEFT_X: i32 = -3678;
const SPAN_X: f32 = 7612.0;
const TOP_Y: i32 = 2478;
const SPAN_Y: f32 = 5065.0;

/// Holds one input report, report ID first.
pub type Report = heapless::Vec<u8, MAX_REPORT_LEN>;

pub(crate) mod state {
    pub const START: u8 = 3;
    pub const ACTIVE: u8 = 4;
    pub const STOP: u8 = 7;
}

pub(crate) mod finger {
    pub const UNDEFINED: u8 = 0;
    pub const THUMB: u8 = 1;
    /// Lists index, middle, ring and little, handed out in landing order.
    pub const POOL: [u8; 4] = [2, 3, 4, 5];
    pub const PALM: u8 = 6;
}

pub(crate) struct Record {
    pub identifier: u8,
    pub x: i32,
    pub y: i32,
    pub finger_type: u8,
    pub state: u8,
    pub shape: Shape,
}

/// Converts millimeters from the pad's top-left corner to report coordinates.
#[derive(Clone, Copy)]
pub(crate) struct Scale {
    pub width_mm: f32,
    pub height_mm: f32,
}

impl Scale {
    pub(crate) fn units(self, x_mm: f32, y_mm: f32) -> (i32, i32) {
        let across = (x_mm / self.width_mm).clamp(0.0, 1.0);
        let down = (y_mm / self.height_mm).clamp(0.0, 1.0);
        (
            LEFT_X + round_non_negative(across * SPAN_X),
            TOP_Y - round_non_negative(down * SPAN_Y),
        )
    }
}

fn round_non_negative(value: f32) -> i32 {
    (value + 0.5) as i32
}

pub(crate) fn header(button: bool, is_touching: bool, ms: u64) -> Report {
    let touching = if is_touching { TOUCHING } else { NOT_TOUCHING };
    let bytes = [
        REPORT_ID,
        button.into(),
        0,
        0,
        0,
        0,
        0,
        touching,
        HEADER_CONSTANT,
        0,
        0,
        0,
    ];
    let mut report = Report::new();
    // cannot fail because a report is longer than its header
    let _ = report.extend_from_slice(&bytes);
    set_timestamp(&mut report, ms);
    report
}

/// Wraps `ms` to the field's 21 bits.
pub(crate) fn set_timestamp(report: &mut Report, ms: u64) {
    let field = ((ms as u32) << TIMESTAMP_SHIFT) | TIMESTAMP_LOW_BITS;
    report[TIMESTAMP_AT..HEADER_LEN].copy_from_slice(&field.to_le_bytes()[..3]);
}

pub(crate) fn push_record(report: &mut Report, record: &Record) {
    let packed = (record.x as u32 & COORDINATE_MASK)
        | ((record.y as u32 & COORDINATE_MASK) << Y_SHIFT)
        | ((u32::from(record.finger_type) & THREE_BITS) << FINGER_TYPE_SHIFT)
        | ((u32::from(record.state) & THREE_BITS) << STATE_SHIFT);
    let [byte0, byte1, byte2, byte3] = packed.to_le_bytes();
    let shape = record.shape;
    let identifier = record.identifier & IDENTIFIER_MASK;
    let bytes = [
        byte0,
        byte1,
        byte2,
        byte3,
        shape.major,
        shape.minor,
        shape.size,
        shape.pressure,
        identifier | (ORIENTATION << ORIENTATION_SHIFT),
    ];
    // cannot fail because a frame adds at most MAX_RECORDS records
    let _ = report.extend_from_slice(&bytes);
}

pub(crate) fn has_records(report: &Report) -> bool {
    report.len() > HEADER_LEN
}

/// Clears the first record's finger type and state, as VoodooInput does.
pub(crate) fn clear_first_type_and_state(report: &mut Report) {
    if let Some(byte) = report.get_mut(FIRST_TYPE_AND_STATE_AT) {
        *byte &= Y_TOP_BITS;
    }
}

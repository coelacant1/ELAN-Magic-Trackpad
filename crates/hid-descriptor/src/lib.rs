//! HID report descriptor parsing for Precision Touchpads (HID 1.11 section 6.2.2).

#![no_std]

mod field;
mod parser;

pub use field::{Field, ReportKind, Unit, set_if_present};
pub use parser::{Error, parse};

const fn usage(page: u16, id: u16) -> u32 {
    ((page as u32) << 16) | id as u32
}

mod usages {
    use super::usage;
    pub const GD_X: u32 = usage(0x01, 0x30);
    pub const GD_Y: u32 = usage(0x01, 0x31);
    pub const BUTTON_1: u32 = usage(0x09, 0x01);
    pub const DIG_TOUCH_PAD: u32 = usage(0x0D, 0x05);
    pub const DIG_FINGER: u32 = usage(0x0D, 0x22);
    pub const DIG_TIP_SWITCH: u32 = usage(0x0D, 0x42);
    pub const DIG_CONFIDENCE: u32 = usage(0x0D, 0x47);
    pub const DIG_CONTACT_ID: u32 = usage(0x0D, 0x51);
    pub const DIG_INPUT_MODE: u32 = usage(0x0D, 0x52);
    pub const DIG_CONTACT_COUNT: u32 = usage(0x0D, 0x54);
    pub const DIG_CONTACT_COUNT_MAX: u32 = usage(0x0D, 0x55);
    pub const DIG_SCAN_TIME: u32 = usage(0x0D, 0x56);
    pub const DIG_SURFACE_SWITCH: u32 = usage(0x0D, 0x57);
    pub const DIG_BUTTON_SWITCH: u32 = usage(0x0D, 0x58);
    pub const DIG_PAD_TYPE: u32 = usage(0x0D, 0x59);
    pub const DIG_LATENCY_MODE: u32 = usage(0x0D, 0x60);
    pub const VENDOR_PTP_CERT_BLOB: u32 = usage(0xFF00, 0xC5);
}

pub const MAX_FINGERS: usize = 10;
const MAX_REPORT_IDS: usize = 256;
const REPORT_KINDS: usize = 3;
const BUTTON_COUNT: usize = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FingerFields {
    pub tip: Option<Field>,
    pub confidence: Option<Field>,
    pub contact_id: Option<Field>,
    pub x: Option<Field>,
    pub y: Option<Field>,
}

#[derive(Clone, Debug, PartialEq)]
struct ReportBits([[u16; MAX_REPORT_IDS]; REPORT_KINDS]);

impl Default for ReportBits {
    fn default() -> Self {
        Self([[0; MAX_REPORT_IDS]; REPORT_KINDS])
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PtpLayout {
    pub uses_report_ids: bool,
    pub touch_report_id: Option<u8>,
    pub fingers: heapless::Vec<FingerFields, MAX_FINGERS>,
    pub contact_count: Option<Field>,
    pub scan_time: Option<Field>,
    pub buttons: [Option<Field>; BUTTON_COUNT],

    pub input_mode: Option<Field>,
    pub contact_count_max: Option<Field>,
    pub pad_type: Option<Field>,
    pub surface_switch: Option<Field>,
    pub button_switch: Option<Field>,
    pub latency_mode: Option<Field>,
    pub cert_blob: Option<Field>,

    report_bits: ReportBits,
}

impl PtpLayout {
    pub fn is_touchpad(&self) -> bool {
        let has_position = |finger: &FingerFields| finger.x.is_some() && finger.y.is_some();
        self.touch_report_id.is_some() && self.fingers.first().is_some_and(has_position)
    }

    pub fn report_bits(&self, kind: ReportKind, id: u8) -> u16 {
        self.report_bits.0[kind as usize][usize::from(id)]
    }

    /// Excludes the report ID byte.
    pub fn report_len(&self, kind: ReportKind, id: u8) -> usize {
        usize::from(self.report_bits(kind, id)).div_ceil(8)
    }

    pub fn report_ids(&self, kind: ReportKind) -> impl Iterator<Item = u8> + '_ {
        (0..=u8::MAX).filter(move |&id| self.report_bits(kind, id) > 0)
    }
}

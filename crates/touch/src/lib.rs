//! Touch frames in millimeters, assembled from Precision Touchpad reports.
//!
//! ELAN pads (as in the XPS 9520) fill the two trailing "constant" bytes of their hybrid touch
//! report. The bytes hold the contact's strength and size, as in ELAN's native report 0x5C:
//!
//! ```text
//! 04 03 6a 07 60 08 a6 f3 01 80 2a 78
//! id st X(le) Y(le) scan  n  btn P  W
//! ```
//!
//! `P` runs from about 18 (light) to 64 (firm, flat) and correlates 0.78 with area. `W` holds
//! the width in the low nibble and the height in the high nibble, in sensor traces (3.8 mm). A
//! value of 15 is saturated (a palm). Only contact 0 is measured, and continuation reports
//! carry 0xFF.
//!
//! The pad offers nothing more. Native mode (register 0x0300 = 1, report 0x5C) has the same
//! layout but drops the button. There's no hover signal, and palms produce no reports in
//! either mode. The raw capacitance feature (0x0C) is empty. The only public reader gates it
//! behind hashed commands ELAN supplies under NDA.

#![no_std]

mod assembler;
pub mod synthetic;

pub use assembler::FrameAssembler;
pub use hid_descriptor::MAX_FINGERS;
use hid_descriptor::{Field, FingerFields, PtpLayout, ReportKind};

pub const ELAN_VENDOR_ID: u16 = 0x04F3;
const BYTE_BITS: u16 = 8;
/// Holds the pressure byte, then the size byte.
const ELAN_TRAILER_BITS: u16 = 2 * BYTE_BITS;

/// Position in millimeters from the pad's top-left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Contact {
    pub id: u8,
    pub x_mm: f32,
    pub y_mm: f32,
    pub confident: bool,
    /// ELAN: ~18 light .. ~64 firm/flat.
    pub pressure: Option<u8>,
    /// Width and height in sensor traces.
    pub size: Option<(u8, u8)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub contacts: heapless::Vec<Contact, MAX_FINGERS>,
    pub button: bool,
    pub scan_time_100us: Option<u16>,
}

impl Frame {
    pub fn fingers(&self) -> impl Iterator<Item = &Contact> {
        self.contacts.iter().filter(|contact| contact.confident)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub width_mm: f32,
    pub height_mm: f32,
    mm_per_unit_x: f32,
    mm_per_unit_y: f32,
    min_x: i32,
    min_y: i32,
}

impl Geometry {
    /// Assumes square units when the descriptor has no physical extents.
    fn from_fields(x: &Field, y: &Field, fallback_width_mm: f32) -> Self {
        let span_x = x.logical_span() as f32;
        let span_y = y.logical_span() as f32;
        let mm_per_unit_x = x.extent_mm().unwrap_or(fallback_width_mm) / span_x;
        let mm_per_unit_y = y
            .extent_mm()
            .map_or(mm_per_unit_x, |height| height / span_y);
        Self {
            width_mm: mm_per_unit_x * span_x,
            height_mm: mm_per_unit_y * span_y,
            mm_per_unit_x,
            mm_per_unit_y,
            min_x: x.logical_min,
            min_y: y.logical_min,
        }
    }

    fn to_mm(self, x: i32, y: i32) -> (f32, f32) {
        let from_left = x.saturating_sub(self.min_x) as f32;
        let from_top = y.saturating_sub(self.min_y) as f32;
        (
            from_left * self.mm_per_unit_x,
            from_top * self.mm_per_unit_y,
        )
    }
}

/// The ELAN trailer bytes (see the crate docs); empty on other pads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Extras {
    pub pressure: Option<Field>,
    pub size: Option<Field>,
}

impl Extras {
    pub fn detect(layout: &PtpLayout, vendor_id: u16) -> Self {
        let (Some(report_id), [hybrid_finger]) = (layout.touch_report_id, &layout.fingers[..])
        else {
            return Self::default();
        };
        let total = layout.report_bits(ReportKind::Input, report_id);
        let declared_end = end_of_declared_fields(layout, hybrid_finger).unwrap_or(total);
        let spare_bits = total.saturating_sub(declared_end);
        if vendor_id != ELAN_VENDOR_ID || spare_bits < ELAN_TRAILER_BITS {
            return Self::default();
        }
        let byte = |bit_offset| {
            let bits = BYTE_BITS as u8;
            Field {
                report_id,
                bit_offset,
                bits,
                logical_max: 255,
                ..Field::default()
            }
        };
        Self {
            pressure: Some(byte(total - ELAN_TRAILER_BITS)),
            size: Some(byte(total - BYTE_BITS)),
        }
    }
}

fn end_of_declared_fields(layout: &PtpLayout, finger: &FingerFields) -> Option<u16> {
    let per_finger = [
        finger.tip,
        finger.confidence,
        finger.contact_id,
        finger.x,
        finger.y,
    ];
    let per_report = [layout.contact_count, layout.scan_time];
    let fields = per_finger
        .iter()
        .chain(&per_report)
        .chain(&layout.buttons)
        .flatten();
    fields
        .map(|field| field.bit_offset.saturating_add(field.bits.into()))
        .max()
}

/// Contacts that start while a palm is detected stay palms until they lift. Contacts already
/// down keep working, so a resting hand doesn't block a pointing finger.
#[derive(Clone, Copy, Debug, Default)]
pub struct PalmGuard {
    touching: u16,
    guarded: u16,
}

impl PalmGuard {
    pub fn apply(&mut self, frame: &mut Frame, palm: bool) {
        let touching = frame
            .contacts
            .iter()
            .fold(0, |ids, contact| ids | id_bit(contact.id));
        let started = touching & !self.touching;
        if palm {
            self.guarded |= started;
        }
        self.guarded &= touching;
        self.touching = touching;
        for contact in &mut frame.contacts {
            contact.confident &= self.guarded & id_bit(contact.id) == 0;
        }
    }
}

fn id_bit(contact_id: u8) -> u16 {
    1 << (contact_id & 15)
}

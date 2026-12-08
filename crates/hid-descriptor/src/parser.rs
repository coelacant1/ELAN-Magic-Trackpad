//! Report descriptor items and the touchpad fields they declare.

use heapless::Vec;

use crate::usages::*;
use crate::{Field, FingerFields, PtpLayout, ReportKind, Unit, usage};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Truncated,
    PushOverflow,
}

const MAX_USAGES: usize = 64;
const MAX_PUSHES: usize = 4;
const MAX_DEPTH: usize = 16;

const LONG_ITEM_PREFIX: u8 = 0xFE;
/// Counts the prefix, size and tag bytes before a long item's data.
const LONG_ITEM_HEADER_LEN: usize = 3;
const SIZE_CODE_FOUR_BYTES: u8 = 3;
const CERT_BLOB_BITS: u32 = 256 * 8;

mod item_type {
    pub const MAIN: u8 = 0;
    pub const GLOBAL: u8 = 1;
    pub const LOCAL: u8 = 2;
}

mod main_tag {
    pub const INPUT: u8 = 0x8;
    pub const OUTPUT: u8 = 0x9;
    pub const COLLECTION: u8 = 0xA;
    pub const FEATURE: u8 = 0xB;
    pub const END_COLLECTION: u8 = 0xC;
}

mod global_tag {
    pub const USAGE_PAGE: u8 = 0x0;
    pub const LOGICAL_MIN: u8 = 0x1;
    pub const LOGICAL_MAX: u8 = 0x2;
    pub const PHYSICAL_MIN: u8 = 0x3;
    pub const PHYSICAL_MAX: u8 = 0x4;
    pub const UNIT_EXPONENT: u8 = 0x5;
    pub const UNIT: u8 = 0x6;
    pub const REPORT_SIZE: u8 = 0x7;
    pub const REPORT_ID: u8 = 0x8;
    pub const REPORT_COUNT: u8 = 0x9;
    pub const PUSH: u8 = 0xA;
    pub const POP: u8 = 0xB;
}

mod local_tag {
    pub const USAGE: u8 = 0x0;
    pub const USAGE_MIN: u8 = 0x1;
    pub const USAGE_MAX: u8 = 0x2;
}

mod main_flag {
    pub const CONSTANT: u32 = 1 << 0;
    pub const VARIABLE: u32 = 1 << 1;
}

/// Holds both decodings of an item's data because the tag picks one.
#[derive(Clone, Copy, Default)]
struct Value {
    signed: i32,
    unsigned: u32,
}

impl Value {
    /// Reads a maximum as unsigned above a non-negative minimum, as Linux does.
    fn max_above(self, min: i32) -> i32 {
        if min < 0 {
            self.signed
        } else {
            self.unsigned as i32
        }
    }

    /// Reads a value that fits a nibble as 4-bit two's complement.
    fn unit_exponent(self) -> i8 {
        if self.unsigned <= 0xF {
            ((self.unsigned as i8) << 4) >> 4
        } else {
            self.signed as i8
        }
    }
}

struct Item {
    kind: u8,
    tag: u8,
    size: usize,
    value: Value,
}

struct Items<'a> {
    descriptor: &'a [u8],
    at: usize,
}

impl Items<'_> {
    fn short(&mut self, prefix: u8) -> Result<Item, Error> {
        let size = match prefix & 3 {
            SIZE_CODE_FOUR_BYTES => 4,
            code => usize::from(code),
        };
        let start = self.at + 1;
        let data = self.descriptor.get(start..start + size);
        let data = data.ok_or(Error::Truncated)?;
        self.at = start + size;
        let unsigned = data
            .iter()
            .rev()
            .fold(0, |acc, &b| (acc << 8) | u32::from(b));
        let signed = match size {
            1 => i32::from(unsigned as u8 as i8),
            2 => i32::from(unsigned as u16 as i16),
            _ => unsigned as i32,
        };
        let value = Value { signed, unsigned };
        Ok(Item {
            kind: (prefix >> 2) & 3,
            tag: prefix >> 4,
            size,
            value,
        })
    }
}

impl Iterator for Items<'_> {
    type Item = Result<Item, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let &prefix = self.descriptor.get(self.at)?;
            if prefix != LONG_ITEM_PREFIX {
                return Some(self.short(prefix));
            }
            let Some(&size) = self.descriptor.get(self.at + 1) else {
                return Some(Err(Error::Truncated));
            };
            self.at += LONG_ITEM_HEADER_LEN + usize::from(size);
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Globals {
    page: u16,
    logical_min: i32,
    logical_max: Value,
    physical_min: i32,
    physical_max: Value,
    unit: Unit,
    report_size: u32,
    report_count: u32,
    report_id: u8,
}

impl Globals {
    fn field(&self, bit_offset: u16) -> Field {
        Field {
            report_id: self.report_id,
            bit_offset,
            bits: self.report_size.min(u32::BITS) as u8,
            logical_min: self.logical_min,
            logical_max: self.logical_max.max_above(self.logical_min),
            physical_min: self.physical_min,
            physical_max: self.physical_max.max_above(self.physical_min),
            unit: self.unit,
        }
    }
}

#[derive(Default)]
struct Locals {
    usages: Vec<u32, MAX_USAGES>,
    range: Option<(u32, u32)>,
}

impl Locals {
    fn usage(&self, index: u32) -> u32 {
        if let Some((min, max)) = self.range {
            min.saturating_add(index).min(max)
        } else if let Some(last) = self.usages.last() {
            *self.usages.get(index as usize).unwrap_or(last)
        } else {
            0
        }
    }

    fn first(&self) -> u32 {
        let range_min = self.range.map(|(min, _)| min);
        self.usages.first().copied().or(range_min).unwrap_or(0)
    }
}

#[derive(Clone, Copy)]
struct Collection {
    usage: u32,
    finger: Option<usize>,
}

#[derive(Default)]
struct Parser {
    layout: PtpLayout,
    globals: Globals,
    pushed: Vec<Globals, MAX_PUSHES>,
    locals: Locals,
    collections: Vec<Collection, MAX_DEPTH>,
    untracked_depth: usize,
}

impl Parser {
    fn global(&mut self, item: &Item) -> Result<(), Error> {
        let g = &mut self.globals;
        let Value { signed, unsigned } = item.value;
        match item.tag {
            global_tag::USAGE_PAGE => g.page = unsigned as u16,
            global_tag::LOGICAL_MIN => g.logical_min = signed,
            global_tag::LOGICAL_MAX => g.logical_max = item.value,
            global_tag::PHYSICAL_MIN => g.physical_min = signed,
            global_tag::PHYSICAL_MAX => g.physical_max = item.value,
            global_tag::UNIT_EXPONENT => g.unit.exponent = item.value.unit_exponent(),
            global_tag::UNIT => g.unit.raw = unsigned,
            global_tag::REPORT_SIZE => g.report_size = unsigned,
            global_tag::REPORT_ID => {
                g.report_id = unsigned as u8;
                self.layout.uses_report_ids = true;
            }
            global_tag::REPORT_COUNT => g.report_count = unsigned,
            global_tag::PUSH => self.pushed.push(*g).map_err(|_| Error::PushOverflow)?,
            global_tag::POP => *g = self.pushed.pop().unwrap_or(*g),
            _ => {}
        }
        Ok(())
    }

    fn local(&mut self, item: &Item) {
        let unsigned = item.value.unsigned;
        let is_extended = item.size == 4;
        let usage = if is_extended {
            unsigned
        } else {
            usage(self.globals.page, unsigned as u16)
        };
        let range = &mut self.locals.range;
        match item.tag {
            local_tag::USAGE => {
                // drop usages past MAX_USAGES because no touchpad field indexes that high
                let _ = self.locals.usages.push(usage);
            }
            local_tag::USAGE_MIN => *range = Some((usage, range.map_or(usage, |r| r.1))),
            local_tag::USAGE_MAX => *range = Some((range.map_or(usage, |r| r.0), usage)),
            _ => {}
        }
    }

    fn main(&mut self, item: &Item) {
        match item.tag {
            main_tag::COLLECTION => self.open_collection(),
            main_tag::END_COLLECTION => self.close_collection(),
            main_tag::INPUT => self.fields(ReportKind::Input, item.value.unsigned),
            main_tag::OUTPUT => self.fields(ReportKind::Output, item.value.unsigned),
            main_tag::FEATURE => self.fields(ReportKind::Feature, item.value.unsigned),
            _ => {}
        }
        self.locals = Locals::default();
    }

    fn in_touchpad(&self) -> bool {
        self.collections.iter().any(|c| c.usage == DIG_TOUCH_PAD)
    }

    fn open_collection(&mut self) {
        let usage = self.locals.first();
        let is_finger = usage == DIG_FINGER && self.in_touchpad();
        let fingers = &mut self.layout.fingers;
        let is_tracked = is_finger && fingers.push(FingerFields::default()).is_ok();
        let finger = is_tracked.then(|| fingers.len() - 1);
        if self.collections.push(Collection { usage, finger }).is_err() {
            self.untracked_depth += 1;
        }
    }

    fn close_collection(&mut self) {
        if self.untracked_depth > 0 {
            self.untracked_depth -= 1;
        } else {
            self.collections.pop();
        }
    }

    fn fields(&mut self, kind: ReportKind, flags: u32) {
        let g = self.globals;
        let item_bits = g.report_size.saturating_mul(g.report_count);
        let report_bits = &mut self.layout.report_bits.0[kind as usize][usize::from(g.report_id)];
        let base = *report_bits;
        *report_bits = base.saturating_add(u16::try_from(item_bits).unwrap_or(u16::MAX));
        if flags & main_flag::CONSTANT != 0 || g.report_size == 0 {
            return;
        }
        let tags_blob = self.locals.usage(0) == VENDOR_PTP_CERT_BLOB;
        if kind == ReportKind::Feature && tags_blob && item_bits >= CERT_BLOB_BITS {
            // prefer the 256-byte blob because some pads tag a short report too
            self.layout.cert_blob = Some(g.field(base));
            return;
        }
        let is_variable = flags & main_flag::VARIABLE != 0;
        for index in 0..g.report_count {
            let bit_offset = index.saturating_mul(g.report_size);
            // stop at the end of a report's u16 bit range
            let Ok(bit_offset) = u16::try_from(bit_offset.saturating_add(base.into())) else {
                break;
            };
            let usage = self.locals.usage(index);
            if let Some(slot) = self.slot(kind, usage, is_variable) {
                slot.get_or_insert(g.field(bit_offset));
            }
        }
    }

    fn slot(
        &mut self,
        kind: ReportKind,
        usage: u32,
        is_variable: bool,
    ) -> Option<&mut Option<Field>> {
        match kind {
            ReportKind::Feature if is_variable || usage == VENDOR_PTP_CERT_BLOB => {
                self.feature_slot(usage)
            }
            ReportKind::Input if is_variable && self.in_touchpad() => self.input_slot(usage),
            _ => None,
        }
    }

    fn feature_slot(&mut self, usage: u32) -> Option<&mut Option<Field>> {
        let layout = &mut self.layout;
        match usage {
            DIG_INPUT_MODE => Some(&mut layout.input_mode),
            DIG_CONTACT_COUNT_MAX => Some(&mut layout.contact_count_max),
            DIG_PAD_TYPE => Some(&mut layout.pad_type),
            DIG_SURFACE_SWITCH => Some(&mut layout.surface_switch),
            DIG_BUTTON_SWITCH => Some(&mut layout.button_switch),
            DIG_LATENCY_MODE => Some(&mut layout.latency_mode),
            VENDOR_PTP_CERT_BLOB => Some(&mut layout.cert_blob),
            _ => None,
        }
    }

    fn input_slot(&mut self, usage: u32) -> Option<&mut Option<Field>> {
        let layout = &mut self.layout;
        let Some(finger) = self.collections.iter().rev().find_map(|c| c.finger) else {
            return match usage {
                DIG_CONTACT_COUNT => Some(&mut layout.contact_count),
                DIG_SCAN_TIME => Some(&mut layout.scan_time),
                _ => layout
                    .buttons
                    .get_mut(usage.checked_sub(BUTTON_1)? as usize),
            };
        };
        if usage == GD_X {
            layout.touch_report_id.get_or_insert(self.globals.report_id);
        }
        let finger = &mut layout.fingers[finger];
        match usage {
            DIG_TIP_SWITCH => Some(&mut finger.tip),
            DIG_CONFIDENCE => Some(&mut finger.confidence),
            DIG_CONTACT_ID => Some(&mut finger.contact_id),
            GD_X => Some(&mut finger.x),
            GD_Y => Some(&mut finger.y),
            _ => None,
        }
    }
}

/// Succeeds for any well-formed descriptor; check [`PtpLayout::is_touchpad`].
pub fn parse(descriptor: &[u8]) -> Result<PtpLayout, Error> {
    let mut parser = Parser::default();
    for item in (Items { descriptor, at: 0 }) {
        let item = item?;
        match item.kind {
            item_type::MAIN => parser.main(&item),
            item_type::GLOBAL => parser.global(&item)?,
            item_type::LOCAL => parser.local(&item),
            _ => {}
        }
    }
    Ok(parser.layout)
}

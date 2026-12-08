/// Masks a Unit item's system nibble (HID 1.11 section 6.2.2.7).
const UNIT_SYSTEM_MASK: u32 = 0xF;
const UNIT_SYSTEM_SI_LINEAR: u32 = 1;
const UNIT_SYSTEM_ENGLISH_LINEAR: u32 = 3;
const MM_PER_CM: f32 = 10.0;
const MM_PER_INCH: f32 = 25.4;
const MAX_BITS: u8 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ReportKind {
    Input = 0,
    Output = 1,
    Feature = 2,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Unit {
    pub raw: u32,
    pub exponent: i8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Field {
    pub report_id: u8,
    /// Counted from the first byte after the report ID.
    pub bit_offset: u16,
    pub bits: u8,
    pub logical_min: i32,
    pub logical_max: i32,
    pub physical_min: i32,
    pub physical_max: i32,
    pub unit: Unit,
}

impl Field {
    /// Reads bits past the end of the data as zero.
    pub fn get(&self, data_after_report_id: &[u8]) -> i32 {
        let mut value: u32 = 0;
        for bit in 0..self.width() {
            let at = u32::from(self.bit_offset) + bit;
            let Some(byte) = data_after_report_id.get((at / 8) as usize) else {
                break;
            };
            value |= u32::from((byte >> (at % 8)) & 1) << bit;
        }
        let sign_extends = self.logical_min < 0 && (1..u32::BITS).contains(&self.width());
        if sign_extends && (value >> (self.width() - 1)) & 1 != 0 {
            value |= u32::MAX << self.width();
        }
        value as i32
    }

    /// Drops bits past the end of the data.
    pub fn set(&self, data_after_report_id: &mut [u8], value: i32) {
        for bit in 0..self.width() {
            let at = u32::from(self.bit_offset) + bit;
            let Some(byte) = data_after_report_id.get_mut((at / 8) as usize) else {
                break;
            };
            let mask = 1u8 << (at % 8);
            if (value as u32 >> bit) & 1 != 0 {
                *byte |= mask
            } else {
                *byte &= !mask
            }
        }
    }

    pub fn extent_mm(&self) -> Option<f32> {
        if self.physical_max <= self.physical_min {
            return None;
        }
        let extent = self.physical_max as f32 - self.physical_min as f32;
        let exponent = self.unit.exponent;
        let scale = (0..exponent.unsigned_abs()).fold(1.0, |scale, _| scale * 10.0);
        let extent = if exponent < 0 {
            extent / scale
        } else {
            extent * scale
        };
        match self.unit.raw & UNIT_SYSTEM_MASK {
            UNIT_SYSTEM_SI_LINEAR => Some(extent * MM_PER_CM),
            UNIT_SYSTEM_ENGLISH_LINEAR => Some(extent * MM_PER_INCH),
            _ => None,
        }
    }

    /// At least 1, so it is safe to divide by.
    pub fn logical_span(&self) -> i32 {
        self.logical_max.saturating_sub(self.logical_min).max(1)
    }

    fn width(&self) -> u32 {
        u32::from(self.bits.min(MAX_BITS))
    }
}

/// Writes `value` to a field the layout may lack.
pub fn set_if_present(field: Option<Field>, data_after_report_id: &mut [u8], value: i32) {
    if let Some(field) = field {
        field.set(data_after_report_id, value);
    }
}

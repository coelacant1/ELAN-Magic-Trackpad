//! The axes, size and pressure a contact reports.
//!
//! The fixed shapes come from captures of a real Magic Trackpad 2. An ELAN pad measures the
//! first contact's width and height in sensor traces of 3.8 mm; a typical fingertip covers
//! 6 to 7 traces, which matches the major axis of 0x66 in the captures.
//!
//! The measured shape is limited at both ends. macOS treats a contact below the lightest
//! touch of a real device as hovering, which loses light taps such as a two-finger
//! right-click. A firm press of 11 by 8 traces must stay below the size of a palm, which
//! macOS rejects itself.

use touch::Contact;

/// Scales sensor traces to axis units.
const AXIS_UNITS_PER_TRACE: u16 = 16;
const MAJOR_RANGE: (u8, u8) = (0x50, 0xA0);
const MINOR_RANGE: (u8, u8) = (0x48, 0x90);
// scale a trace area (width x height) into the size range
const SIZE_PER_AREA: (u32, u32) = (2, 3);
const SIZE_RANGE: (u8, u8) = (0x14, 0x40);
const MIN_PRESSURE: u8 = 0x19;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Shape {
    pub major: u8,
    pub minor: u8,
    pub size: u8,
    pub pressure: u8,
}

impl Shape {
    pub(crate) const FINGER: Self = Self::new(0x66, 0x58, 0x17, 0x25);
    pub(crate) const THUMB: Self = Self::new(0x80, 0x58, 0x17, 0x25);
    pub(crate) const PALM: Self = Self::new(0xC0, 0xA0, 0x40, 0x20);
    pub(crate) const LIFTED: Self = Self::new(0, 0, 0, 0);

    const fn new(major: u8, minor: u8, size: u8, pressure: u8) -> Self {
        Self {
            major,
            minor,
            size,
            pressure,
        }
    }

    /// Returns nothing for a contact the pad did not measure.
    pub(crate) fn measured(contact: &Contact) -> Option<Self> {
        let (width, height) = contact.size?;
        let pressure = contact.pressure?;
        let area = u32::from(width) * u32::from(height);
        let (min_size, max_size) = SIZE_RANGE;
        Some(Self {
            major: axis(width.max(height), MAJOR_RANGE),
            minor: axis(width.min(height), MINOR_RANGE),
            size: (area * SIZE_PER_AREA.0 / SIZE_PER_AREA.1).clamp(min_size.into(), max_size.into())
                as u8,
            pressure: pressure.max(MIN_PRESSURE),
        })
    }
}

fn axis(traces: u8, (min, max): (u8, u8)) -> u8 {
    let units = u16::from(traces) * AXIS_UNITS_PER_TRACE;
    units.clamp(min.into(), max.into()) as u8
}

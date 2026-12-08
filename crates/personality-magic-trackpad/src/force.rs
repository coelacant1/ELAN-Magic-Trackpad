//! Force Click from a pad whose button only clicks.
//!
//! The pressure of the pressing contact rises with the strength an ELAN pad measures. On
//! other pads it ramps to the maximum once the click has been held still.

use libm::hypotf;
use touch::Frame;

/// The pressure of a contact under a plain click.
pub(crate) const CLICK_PRESSURE: u8 = 0x78;
const MAX_PRESSURE: u8 = 0xFF;
const HOLD_MS: u64 = 400;
const RAMP_MS: u64 = 100;
/// Ends the timed Force Click for a contact that moves this far.
const STILL_MM: f32 = 1.5;
/// Adds this much pressure per unit of strength gained since the click.
const PRESSURE_PER_STRENGTH: u16 = 16;

#[derive(Clone, Copy)]
struct Press {
    since_ms: u64,
    pad_id: u8,
    x_mm: f32,
    y_mm: f32,
    is_still: bool,
    /// Holds the contact's strength when the button went down, if measured.
    base_strength: Option<u8>,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct ForceClick {
    press: Option<Press>,
}

impl ForceClick {
    /// Returns the pressing contact's pad ID and its pressure, if raised.
    pub(crate) fn pressure(&mut self, frame: &Frame, ms: u64) -> Option<(u8, u8)> {
        if !frame.button {
            self.press = None;
            return None;
        }
        let press = match &mut self.press {
            Some(press) => press,
            None => {
                let contact = frame.fingers().next()?;
                self.press.insert(Press {
                    since_ms: ms,
                    pad_id: contact.id,
                    x_mm: contact.x_mm,
                    y_mm: contact.y_mm,
                    is_still: true,
                    base_strength: contact.pressure,
                })
            }
        };
        let current = frame.fingers().find(|contact| contact.id == press.pad_id);
        press.is_still &= current.is_some_and(|contact| {
            hypotf(contact.x_mm - press.x_mm, contact.y_mm - press.y_mm) < STILL_MM
        });
        let strength = current.and_then(|contact| contact.pressure);
        let measured = press.base_strength.zip(strength).map(|(base, now)| {
            let gained = u16::from(now.saturating_sub(base));
            let pressure = u16::from(CLICK_PRESSURE) + gained * PRESSURE_PER_STRENGTH;
            pressure.min(MAX_PRESSURE.into()) as u8
        });
        let held_ms = ms.saturating_sub(press.since_ms);
        let timed = (press.is_still && held_ms >= HOLD_MS).then(|| {
            let ramp_ms = (held_ms - HOLD_MS).min(RAMP_MS);
            let range = u64::from(MAX_PRESSURE - CLICK_PRESSURE);
            (u64::from(CLICK_PRESSURE) + range * ramp_ms / RAMP_MS) as u8
        });
        measured.max(timed).map(|pressure| (press.pad_id, pressure))
    }
}

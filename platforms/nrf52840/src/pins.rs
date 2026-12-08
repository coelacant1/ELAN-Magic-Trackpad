//! Electrical checks of the I2C lines before the bus takes the pins.

use embassy_nrf::Peri;
use embassy_nrf::gpio::{Flex, Pin, Pull};

const PULL_SETTLE_CYCLES: u32 = 25_000;

/// Reads both pins with the given internal pull, then releases them.
fn levels(a: Peri<'_, impl Pin>, b: Peri<'_, impl Pin>, pull: Pull) -> (bool, bool) {
    let mut a = Flex::new(a);
    let mut b = Flex::new(b);
    a.set_as_input(pull);
    b.set_as_input(pull);
    cortex_m::asm::delay(PULL_SETTLE_CYCLES);
    let high = (a.is_high(), b.is_high());
    a.set_as_disconnected();
    b.set_as_disconnected();
    high
}

/// Detects external pull-ups on both lines of 4.7 kohm or stronger.
///
/// Weaker ones read low against the internal pull-downs of about 13 kohm.
pub fn has_external_pullups(a: Peri<'_, impl Pin>, b: Peri<'_, impl Pin>) -> bool {
    levels(a, b, Pull::Down) == (true, true)
}

/// Reads both idle lines; low means an unpowered or shorted device.
pub fn high_with_pullups(a: Peri<'_, impl Pin>, b: Peri<'_, impl Pin>) -> (bool, bool) {
    levels(a, b, Pull::Up)
}

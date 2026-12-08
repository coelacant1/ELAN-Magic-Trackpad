//! Electrical checks of the I2C lines before the bus takes the pins.

use embassy_rp::Peri;
use embassy_rp::gpio::{Flex, Pin, Pull};

const PULL_SETTLE_CYCLES: u32 = 25_000;

/// Reads both pins with the given internal pull, then releases them.
fn levels(a: Peri<'_, impl Pin>, b: Peri<'_, impl Pin>, pull: Pull) -> (bool, bool) {
    let mut a = Flex::new(a);
    let mut b = Flex::new(b);
    a.set_as_input();
    b.set_as_input();
    a.set_pull(pull);
    b.set_pull(pull);
    cortex_m::asm::delay(PULL_SETTLE_CYCLES);
    let high = (a.is_high(), b.is_high());
    a.set_pull(Pull::None);
    b.set_pull(Pull::None);
    high
}

/// Detects external pull-ups on both lines, as 400 kHz I2C needs.
pub fn has_external_pullups(a: Peri<'_, impl Pin>, b: Peri<'_, impl Pin>) -> bool {
    levels(a, b, Pull::Down) == (true, true)
}

/// Reads both idle lines; low means an unpowered or shorted device.
pub fn high_with_pullups(a: Peri<'_, impl Pin>, b: Peri<'_, impl Pin>) -> (bool, bool) {
    levels(a, b, Pull::Up)
}

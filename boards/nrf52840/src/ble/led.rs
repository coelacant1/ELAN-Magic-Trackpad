//! Blinks the XIAO's blue LED (active low) during pairing mode.

use core::sync::atomic::{AtomicBool, Ordering};

use embassy_nrf::Peri;
use embassy_nrf::gpio::{Level, Output, OutputDrive};
use embassy_nrf::peripherals::P0_06;
use embassy_time::Timer;

const BLINK_MS: u64 = 250;

static PAIRING: AtomicBool = AtomicBool::new(false);

pub fn set_pairing(pairing: bool) {
    PAIRING.store(pairing, Ordering::Relaxed);
}

pub fn is_pairing() -> bool {
    PAIRING.load(Ordering::Relaxed)
}

#[embassy_executor::task]
pub async fn blue_led_task(pin: Peri<'static, P0_06>) -> ! {
    let mut led = Output::new(pin, Level::High, OutputDrive::Standard);
    loop {
        if is_pairing() {
            led.toggle();
        } else {
            led.set_high();
        }
        Timer::after_millis(BLINK_MS).await;
    }
}

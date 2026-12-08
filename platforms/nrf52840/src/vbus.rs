//! USB power, polled from POWER.USBREGSTATUS while MPSL holds the CLOCK_POWER interrupt.

use embassy_nrf::pac;
use embassy_nrf::usb::vbus_detect::{SoftwareVbusDetect, VbusDetect};
use embassy_sync::once_lock::OnceLock;
use embassy_time::Timer;

const POLL_MS: u64 = 100;

static DETECTOR: OnceLock<SoftwareVbusDetect> = OnceLock::new();

/// (VBUS present, USB regulator output ready).
fn usb_power() -> (bool, bool) {
    let status = pac::POWER.usbregstatus().read();
    (status.vbusdetect(), status.outputrdy())
}

/// Returns whether a cable or charger powers the USB connector.
pub fn is_powered() -> bool {
    usb_power().0
}

pub(crate) fn detector() -> &'static SoftwareVbusDetect {
    DETECTOR.get_or_init(|| {
        let (detected, ready) = usb_power();
        SoftwareVbusDetect::new(detected, ready)
    })
}

/// Passes cable changes to the USB driver.
pub async fn poll() -> ! {
    // create it here too because on battery USB may never start
    let detector = detector();
    let mut was_detected = detector.is_usb_detected();
    // repeat the first ready because it may have followed the driver's start
    let mut was_ready = false;
    loop {
        let (detected, ready) = usb_power();
        let changed = detected != was_detected;
        if changed {
            detector.detected(detected);
        }
        if ready && (changed || !was_ready) {
            detector.ready();
        }
        (was_detected, was_ready) = (detected, ready);
        Timer::after_millis(POLL_MS).await;
    }
}

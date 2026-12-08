//! Picks USB or Bluetooth at boot and restarts when the cable changes.
//!
//! The board uses USB for a computer. It uses Bluetooth after a request (pairing, or a charger
//! with no host). It also uses Bluetooth when nothing powers it over USB (on a battery).

use embassy_executor::Spawner;
use embassy_futures::select::select;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::Timer;
use platform_nrf52840::boot::{self, Boot};
use platform_nrf52840::vbus;

use crate::DEVICE_STATE;

/// Gives a computer this long to configure USB.
const USB_HOST_WAIT_MS: u64 = 3000;
const CABLE_POLL_MS: u64 = 200;

/// Set once the USB device runs.
pub static USB_STARTED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

#[derive(Clone, Copy, Debug)]
pub enum Transport {
    Usb,
    Bluetooth { pairing: bool },
}

#[embassy_executor::task]
async fn vbus_task() -> ! {
    vbus::poll().await
}

#[embassy_executor::task]
async fn transport_task(transport: Transport) -> ! {
    match transport {
        Transport::Usb => leave_usb().await,
        Transport::Bluetooth { .. } => leave_bluetooth().await,
    }
}

/// Restarts on Bluetooth once USB power goes or no computer configures USB.
async fn leave_usb() -> ! {
    // count from when USB starts because finding the pad can take seconds
    let no_host = async {
        USB_STARTED.wait().await;
        Timer::after_millis(USB_HOST_WAIT_MS).await;
        if DEVICE_STATE.is_configured() {
            core::future::pending::<()>().await;
        }
        log::info!("transport: no USB host (a charger?); switching to Bluetooth");
    };
    let unplugged = async {
        while vbus::is_powered() {
            Timer::after_millis(CABLE_POLL_MS).await;
        }
    };
    select(no_host, unplugged).await;
    boot::reboot_into_bluetooth()
}

/// Restarts, which picks USB, when a cable is plugged in.
async fn leave_bluetooth() -> ! {
    let mut was_powered = vbus::is_powered();
    loop {
        Timer::after_millis(CABLE_POLL_MS).await;
        let powered = vbus::is_powered();
        if powered && !was_powered {
            log::info!("transport: USB plugged in; switching to USB");
            boot::restart();
        }
        was_powered = powered;
    }
}

/// Picks the transport and starts watching the cable. Call once.
pub fn start(boot: &mut Boot, spawner: &Spawner) -> Transport {
    // panic at startup if a task is spawned twice (here and below)
    spawner.spawn(vbus_task().expect("vbus task"));
    let transport = match boot.take_bluetooth_request() {
        Some(pairing) => Transport::Bluetooth { pairing },
        None if !vbus::is_powered() => Transport::Bluetooth { pairing: false },
        None => Transport::Usb,
    };
    log::info!("transport: {:?}", transport);
    spawner.spawn(transport_task(transport).expect("transport task"));
    transport
}

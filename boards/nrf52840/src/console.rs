//! Runs the command lines typed on the USB serial port.
//!
//! `bootloader` starts the UF2 bootloader. `usb` restarts, which picks USB when a computer is
//! attached. In a Bluetooth build, `pair` restarts into pairing and `bluetooth` restarts on
//! Bluetooth. `disconnect` drops the link, and the pad service runs every other line.

use embassy_time::Delay;
use platform_nrf52840::boot;

use crate::{LINK, pad};

const BOOTLOADER_COMMAND: &str = "bootloader";
const RESTART_COMMAND: &str = "usb";
#[cfg(not(feature = "ble"))]
const BOARD_HELP: &str = " | bootloader | usb";
#[cfg(feature = "ble")]
const BOARD_HELP: &str = " | bootloader | usb | pair | bluetooth | disconnect";

#[embassy_executor::task]
pub async fn console_task() -> ! {
    loop {
        let line = usb_support::usb_log::CONSOLE.receive().await;
        match line.trim() {
            BOOTLOADER_COMMAND => boot::reboot_to_bootloader(),
            RESTART_COMMAND => boot::restart(),
            #[cfg(feature = "ble")]
            "pair" => boot::reboot_into_pairing(),
            #[cfg(feature = "ble")]
            "bluetooth" => boot::reboot_into_bluetooth(),
            #[cfg(feature = "ble")]
            "disconnect" => crate::ble::request_disconnect(),
            _ => {
                let info = pad::INFO.try_get().copied();
                LINK.console_line(info, &line, &mut Delay, BOARD_HELP).await;
            }
        }
    }
}

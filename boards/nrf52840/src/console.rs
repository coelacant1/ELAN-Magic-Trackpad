//! Runs the command lines typed on the USB serial port.
//!
//! `bootloader` starts the UF2 bootloader (`tools/uf2 reboot` sends it). `usb` restarts. The
//! pad service runs every other line.

use embassy_time::Delay;
use platform_nrf52840::boot;

use crate::{LINK, pad};

const BOOTLOADER_COMMAND: &str = "bootloader";
const RESTART_COMMAND: &str = "usb";
const BOARD_HELP: &str = " | bootloader | usb";

#[embassy_executor::task]
pub async fn console_task() -> ! {
    loop {
        let line = usb_support::usb_log::CONSOLE.receive().await;
        match line.trim() {
            BOOTLOADER_COMMAND => boot::reboot_to_bootloader(),
            RESTART_COMMAND => boot::restart(),
            _ => {
                let info = pad::INFO.try_get().copied();
                LINK.console_line(info, &line, &mut Delay, BOARD_HELP).await;
            }
        }
    }
}

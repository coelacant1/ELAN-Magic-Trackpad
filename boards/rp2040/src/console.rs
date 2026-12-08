//! Runs the command lines typed on the USB serial port.

use embassy_time::Delay;

use crate::{LINK, pad};

#[embassy_executor::task]
pub async fn console_task() -> ! {
    loop {
        let line = usb_support::usb_log::CONSOLE.receive().await;
        let info = pad::INFO.try_get().copied();
        LINK.console_line(info, &line, &mut Delay, "").await;
    }
}

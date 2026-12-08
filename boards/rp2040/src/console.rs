//! Runs the command lines typed on the USB serial port.
//!
//! `inject <fingers> [hold|swipe] [ms]` sends synthetic touches for end-to-end tests. Every other
//! line is a diagnostic command of the pad service.

use embassy_time::Delay;
use pad_service::PadCommand;
use touch::synthetic::Gesture;

use crate::{LINK, pad};

const INJECT_COMMAND: &str = "inject ";

async fn inject(args: &str) {
    let Some(&info) = pad::INFO.try_get() else {
        return log::warn!("inject: no touchpad yet");
    };
    match Gesture::parse(args, touch::MAX_FINGERS) {
        Some(gesture) => LINK.inject(info, &gesture, &mut Delay).await,
        None => log::warn!(
            "inject: expected <fingers 1-{}> [hold|swipe] [ms]",
            touch::MAX_FINGERS
        ),
    }
}

#[embassy_executor::task]
pub async fn console_task() -> ! {
    loop {
        let line = usb_support::usb_log::CONSOLE.receive().await;
        if let Some(args) = line.trim().strip_prefix(INJECT_COMMAND) {
            inject(args).await;
            continue;
        }
        match pad_service::diag::parse(&line) {
            Some(command) if pad::INFO.try_get().is_some() => {
                LINK.commands.send(PadCommand::Diag(command)).await
            }
            Some(_) => log::warn!("no touchpad connected yet"),
            None => log::info!(
                "{} | {}<fingers> [hold|swipe] [ms]",
                pad_service::diag::HELP,
                INJECT_COMMAND
            ),
        }
    }
}

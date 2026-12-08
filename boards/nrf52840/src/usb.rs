//! The XIAO's USB device and its tasks.

use embassy_executor::Spawner;
use embassy_nrf::Peri;
use embassy_nrf::peripherals::USBD;
use embassy_usb::{Builder, Config, UsbDevice};
use platform_nrf52840::UsbDriver;
use usb_support::DeviceState;
use usb_support::usb_log::UsbLog;

use crate::console::console_task;

pub type UsbBuilder = Builder<'static, UsbDriver>;

#[embassy_executor::task]
async fn usb_task(usb: UsbDevice<'static, UsbDriver>, state: &'static DeviceState) -> ! {
    usb_transport::run(usb, state).await
}

#[embassy_executor::task]
async fn usb_log_task(log: UsbLog<'static, UsbDriver>) -> ! {
    log.run().await
}

pub fn builder(
    usbd: Peri<'static, USBD>,
    config: Config<'static>,
    state: &'static DeviceState,
) -> UsbBuilder {
    let driver = platform_nrf52840::usb_driver(usbd);
    usb_transport::builder(driver, config, state)
}

/// Adds the serial log, then runs the device.
pub fn start(mut builder: UsbBuilder, state: &'static DeviceState, spawner: &Spawner) {
    if cfg!(feature = "usb-log") {
        let log = usb_transport::serial_log(&mut builder);
        // panic at startup if a task is spawned twice (here and below)
        spawner.spawn(usb_log_task(log).expect("usb log task"));
        spawner.spawn(console_task().expect("console task"));
    }
    spawner.spawn(usb_task(builder.build(), state).expect("usb task"));
    #[cfg(feature = "ble")]
    crate::transport::USB_STARTED.signal(());
}

//! The RP2040's USB device: its tasks and the reset interface.

use embassy_executor::Spawner;
use embassy_rp::Peri;
use embassy_rp::peripherals::USB;
use embassy_rp::usb::Driver;
use embassy_usb::{Builder, Config, UsbDevice};
use platform_rp2040::Irqs;
use platform_rp2040::reset_interface::ResetInterface;
use static_cell::StaticCell;
use usb_support::usb_log::UsbLog;

use crate::DEVICE_STATE;
use crate::console::console_task;

type UsbDriver = Driver<'static, USB>;
pub type UsbBuilder = Builder<'static, UsbDriver>;

#[embassy_executor::task]
async fn usb_task(usb: UsbDevice<'static, UsbDriver>) -> ! {
    usb_transport::run(usb, &DEVICE_STATE).await
}

#[embassy_executor::task]
async fn usb_log_task(log: UsbLog<'static, UsbDriver>) -> ! {
    log.run().await
}

pub fn builder(usb: Peri<'static, USB>, config: Config<'static>) -> UsbBuilder {
    usb_transport::builder(Driver::new(usb, Irqs), config, &DEVICE_STATE)
}

/// Adds the reset interface and the serial log, then runs the device.
pub fn start(mut builder: UsbBuilder, spawner: &Spawner) {
    static RESET: StaticCell<ResetInterface> = StaticCell::new();
    RESET.init(ResetInterface::default()).install(&mut builder);
    if cfg!(feature = "usb-log") {
        let log = usb_transport::serial_log(&mut builder);
        // panic at startup if a task is spawned twice (here and below)
        spawner.spawn(usb_log_task(log).expect("usb log task"));
        spawner.spawn(console_task().expect("console task"));
    }
    spawner.spawn(usb_task(builder.build()).expect("usb task"));
}

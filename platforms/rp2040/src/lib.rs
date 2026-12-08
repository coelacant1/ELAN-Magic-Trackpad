//! RP2040 support code for the firmware.

#![no_std]

pub mod boot;
pub mod logger;
pub mod pins;
pub mod reset_interface;
pub mod storage;

use embassy_rp::bind_interrupts;
use embassy_rp::peripherals::{I2C0, USB};

bind_interrupts!(pub struct Irqs {
    USBCTRL_IRQ => embassy_rp::usb::InterruptHandler<USB>;
    I2C0_IRQ => embassy_rp::i2c::InterruptHandler<I2C0>;
});

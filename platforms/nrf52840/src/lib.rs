//! nRF52840 support code for the firmware.
//!
//! The radio's Multiprotocol Service Layer (MPSL) reserves interrupt priorities 0 and 1
//! (nRF Connect SDK, "MPSL interrupt configuration"), so the application's interrupts run
//! at priority 2, in the builds without Bluetooth too.
//!
//! USBD needs the 32 MHz crystal (nRF52840 Product Specification, USBD). The low frequency
//! clock runs from the internal RC oscillator, so no 32.768 kHz crystal is needed.

#![no_std]

pub mod boot;
pub mod logger;
pub mod pad_bus;
pub mod pins;
pub mod storage;
#[cfg(feature = "ble")]
pub mod vbus;

use embassy_nrf::config::{Config, HfclkSource, LfclkSource};
use embassy_nrf::interrupt::{InterruptExt, Priority};
use embassy_nrf::peripherals::{TWISPI0, UARTE0, USBD};
use embassy_nrf::usb::Driver;
use embassy_nrf::{Peri, Peripherals, bind_interrupts, interrupt, twim, uarte, usb};

#[cfg(not(feature = "ble"))]
bind_interrupts!(pub struct Irqs {
    USBD => usb::InterruptHandler<USBD>;
    CLOCK_POWER => usb::vbus_detect::InterruptHandler;
    TWISPI0 => twim::InterruptHandler<TWISPI0>;
    UARTE0 => uarte::InterruptHandler<UARTE0>;
});

#[cfg(feature = "ble")]
bind_interrupts!(pub struct Irqs {
    USBD => usb::InterruptHandler<USBD>;
    TWISPI0 => twim::InterruptHandler<TWISPI0>;
    UARTE0 => uarte::InterruptHandler<UARTE0>;
});

const APP_INTERRUPT_PRIORITY: Priority = Priority::P2;

#[cfg(not(feature = "ble"))]
pub type UsbDriver = Driver<'static, usb::vbus_detect::HardwareVbusDetect>;
#[cfg(feature = "ble")]
pub type UsbDriver = Driver<'static, &'static usb::vbus_detect::SoftwareVbusDetect>;

/// Sets the clocks and interrupt priorities. Call once.
pub fn init() -> Peripherals {
    let mut config = Config::default();
    config.hfclk_source = HfclkSource::ExternalXtal;
    config.lfclk_source = LfclkSource::InternalRC;
    config.gpiote_interrupt_priority = APP_INTERRUPT_PRIORITY;
    config.time_interrupt_priority = APP_INTERRUPT_PRIORITY;
    let peripherals = embassy_nrf::init(config);
    for irq in [interrupt::USBD, interrupt::TWISPI0, interrupt::UARTE0] {
        irq.set_priority(APP_INTERRUPT_PRIORITY);
    }
    peripherals
}

#[cfg(not(feature = "ble"))]
pub fn usb_driver(usbd: Peri<'static, USBD>) -> UsbDriver {
    let vbus = usb::vbus_detect::HardwareVbusDetect::new(Irqs);
    Driver::new(usbd, Irqs, vbus)
}

/// [`vbus::poll`] must run in a task to follow the cable.
#[cfg(feature = "ble")]
pub fn usb_driver(usbd: Peri<'static, USBD>) -> UsbDriver {
    Driver::new(usbd, Irqs, vbus::detector())
}

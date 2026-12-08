//! The Raspberry Pi reset interface, so `picotool -f` can reboot a running device.
//!
//! It's a vendor interface (class 0xFF, subclass 0x00, protocol 0x01) without endpoints.
//! Request 1 reboots to BOOTSEL, and the low 7 bits of wValue disable bootloader interfaces.
//! Request 2 reboots into the firmware in flash.

use embassy_usb::control::{OutResponse, Recipient, Request, RequestType};
use embassy_usb::driver::Driver;
use embassy_usb::types::InterfaceNumber;
use embassy_usb::{Builder, Handler};

const CLASS_VENDOR: u8 = 0xFF;
const SUBCLASS: u8 = 0x00;
const PROTOCOL: u8 = 0x01;
const REQUEST_BOOTSEL: u8 = 0x01;
const REQUEST_FLASH: u8 = 0x02;
const INTERFACE_DISABLE_MASK: u16 = 0x7F;

#[derive(Default)]
pub struct ResetInterface {
    interface: Option<InterfaceNumber>,
}

impl ResetInterface {
    pub fn install<'d, D: Driver<'d>>(&'d mut self, builder: &mut Builder<'d, D>) {
        let mut function = builder.function(CLASS_VENDOR, SUBCLASS, PROTOCOL);
        let mut interface = function.interface();
        self.interface = Some(interface.interface_number());
        interface.alt_setting(CLASS_VENDOR, SUBCLASS, PROTOCOL, None);
        drop(function);
        builder.handler(self);
    }

    fn is_addressed_by(&self, request: &Request) -> bool {
        let class_or_vendor = matches!(
            request.request_type,
            RequestType::Class | RequestType::Vendor
        );
        let this_interface = Some(InterfaceNumber(request.index as u8)) == self.interface;
        class_or_vendor && request.recipient == Recipient::Interface && this_interface
    }
}

impl Handler for ResetInterface {
    fn control_out(&mut self, request: Request, _data: &[u8]) -> Option<OutResponse> {
        if !self.is_addressed_by(&request) {
            return None;
        }
        match request.request {
            REQUEST_BOOTSEL => {
                let disabled = u32::from(request.value & INTERFACE_DISABLE_MASK);
                crate::boot::reset_to_bootloader(disabled)
            }
            REQUEST_FLASH => cortex_m::peripheral::SCB::sys_reset(),
            _ => Some(OutResponse::Rejected),
        }
    }
}

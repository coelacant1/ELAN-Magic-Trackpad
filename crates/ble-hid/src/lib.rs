//! HID over GATT (HOGP 1.0): what the Bluetooth transport serves and stores.
//!
//! The radio and the connection are the board's. This crate builds the attribute table for
//! each personality, answers the host's report requests, queues input reports and encodes
//! the bond records, so a computer can test them.

#![no_std]

mod attributes;
mod bonds;
mod magic_trackpad;
mod reports;
mod sink;
mod table;

use trouble_host::prelude::*;

pub use attributes::{Attributes, WriteReply};
pub use bonds::{Bonds, Stored, Subscriptions};
pub use reports::{MagicTrackpadReports, PtpReports, Reports};
pub use sink::{GattSink, InputQueue, InputReport};
pub use table::{Hid, MAX_ATTRIBUTES, Table, TableMemory, add_gap};

pub const DEVICE_NAME: &str = "XPS Touchpad";
const MAX_ADVERTISEMENT_LEN: usize = 31;

pub type Advertisement31 = heapless::Vec<u8, MAX_ADVERTISEMENT_LEN>;

/// Encodes the advertisement; `pairable` also makes the device discoverable.
pub fn advertisement(pairable: bool) -> Advertisement31 {
    let flags = if pairable {
        LE_GENERAL_DISCOVERABLE | BR_EDR_NOT_SUPPORTED
    } else {
        BR_EDR_NOT_SUPPORTED
    };
    let structures = [
        AdStructure::Flags(flags),
        AdStructure::IncompleteServiceUuids16(&[service::HUMAN_INTERFACE_DEVICE.to_le_bytes()]),
        AdStructure::CompleteLocalName(DEVICE_NAME.as_bytes()),
    ];
    let mut data = [0; MAX_ADVERTISEMENT_LEN];
    // panic: the three structures take 21 of the 31 bytes
    let len = AdStructure::encode_slice(&structures, &mut data).expect("advertisement fits");
    data.into_iter().take(len).collect()
}

//! Platform-independent parts shared by the personalities and the boards.

#![no_std]

pub mod boot;
pub mod keys;
pub mod mousekb;
pub mod plan;
pub mod storage;

/// Vendor and product of the Precision Touchpad (a pid.codes test product).
pub const PTP_USB_ID: (u16, u16) = (0x1209, 0x0001);
/// Differs from the personalities' IDs because hosts cache the interface layout.
pub const CONSOLE_USB_ID: (u16, u16) = (0x1209, 0x0002);
/// Apple's vendor ID and the Magic Trackpad 2 product ID.
pub const MAGIC_TRACKPAD_USB_ID: (u16, u16) = (0x05AC, 0x0265);
/// Every ID the bridge enumerates with.
pub const BRIDGE_USB_IDS: [(u16, u16); 3] = [PTP_USB_ID, CONSOLE_USB_ID, MAGIC_TRACKPAD_USB_ID];

/// The USB device the bridge presents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    /// Passes the pad's descriptor through and adds a gesture-engine mouse.
    WindowsPtp,
    MacTrackpad,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HostOs {
    #[default]
    Unknown,
    Windows,
    MacOs,
}

impl From<HostOs> for u8 {
    fn from(host: HostOs) -> u8 {
        match host {
            HostOs::Unknown => 0,
            HostOs::Windows => 1,
            HostOs::MacOs => 2,
        }
    }
}

impl TryFrom<u8> for HostOs {
    type Error = u8;

    fn try_from(code: u8) -> Result<Self, u8> {
        match code {
            0 => Ok(HostOs::Unknown),
            1 => Ok(HostOs::Windows),
            2 => Ok(HostOs::MacOs),
            other => Err(other),
        }
    }
}

impl HostOs {
    pub fn key_profile(self) -> keys::Profile {
        match self {
            HostOs::MacOs | HostOs::Unknown => keys::Profile::Mac,
            HostOs::Windows => keys::Profile::Windows,
        }
    }
}

/// Why a personality stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Reboot(boot::BootRequest),
    Bootloader,
    /// The user asked to pair a new Bluetooth host.
    Pair,
}

/// Takes a personality's input reports: a USB endpoint or a Bluetooth characteristic.
// allow: single-threaded firmware needs no Send bound on the future
#[allow(async_fn_in_trait)]
pub trait ReportSink {
    /// Returns false if the host did not take the report (ID first).
    async fn send(&mut self, report: &[u8]) -> bool;
}

//! The touchpad side of the bridge, independent of the USB personality.
//!
//! USB control handlers must answer synchronously, so they read and update the feature
//! report cache through [`Link`] while [`run`] exchanges reports with the pad.

#![no_std]

mod config;
mod init;
mod link;
mod palm;
mod pump;

pub use i2c_hid;
pub use init::{InitError, PadInfo, discover, init};
pub use link::Link;
pub use pump::run;

/// Fits the Precision Touchpad certification blob (256 bytes).
pub const MAX_FEATURE: usize = 260;
const MAX_REPORT: usize = 64;
/// Counts the length and report ID bytes around a GET_REPORT payload.
const GET_REPORT_OVERHEAD: usize = 3;
const FEATURE_READ_LEN: usize = MAX_FEATURE + GET_REPORT_OVERHEAD;

/// Holds one input report, report ID first if the pad uses IDs.
pub type RawReport = heapless::Vec<u8, MAX_REPORT>;

#[derive(Debug)]
pub enum PadCommand {
    /// Carries the payload without the report ID.
    WriteConfig {
        id: u8,
        payload: config::ConfigReport,
    },
}

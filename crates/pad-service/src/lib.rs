//! The touchpad side of the bridge, independent of the USB personality.
//!
//! USB control handlers must answer synchronously, so they read and update the cache of
//! feature reports through [`Link`]. Meanwhile [`run`] exchanges reports with the pad.

#![no_std]

mod config;
pub mod diag;
mod init;
mod link;
mod palm;
mod pump;
mod startup;

use core::fmt;

pub use i2c_hid;
pub use init::{InitError, PadInfo, discover, init};
pub use link::Link;
pub use pump::run;
pub use startup::{BusState, find, init_with_retry, wait_for_pad};

/// Fits the Precision Touchpad certification blob (256 bytes).
pub const MAX_FEATURE: usize = 260;
const MAX_REPORT: usize = 64;
/// Counts the length and report ID bytes around a GET_REPORT payload.
const GET_REPORT_OVERHEAD: usize = 3;
const FEATURE_READ_LEN: usize = MAX_FEATURE + GET_REPORT_OVERHEAD;
const HEX_BYTES_PER_LINE: usize = 32;

/// Holds one input report, report ID first if the pad uses IDs.
pub type RawReport = heapless::Vec<u8, MAX_REPORT>;

#[derive(Debug)]
pub enum PadCommand {
    /// Carries the payload without the report ID.
    WriteConfig {
        id: u8,
        payload: config::ConfigReport,
    },
    Diag(diag::DiagCommand),
}

struct Hex<'a>(&'a [u8]);

impl fmt::Display for Hex<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x} "))
    }
}

/// Logs `data` as `<tag> +<offset>: <bytes>` lines, the format `padtest` parses.
fn log_hex(tag: impl fmt::Display, data: &[u8]) {
    for (line, chunk) in data.chunks(HEX_BYTES_PER_LINE).enumerate() {
        let offset = line * HEX_BYTES_PER_LINE;
        log::info!("{tag} +{offset:04}: {}", Hex(chunk));
    }
    if data.is_empty() {
        log::info!("{tag}: (empty)");
    }
}

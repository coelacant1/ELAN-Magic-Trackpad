//! Encodes the pad's touch frames as Apple Magic Trackpad 2 multitouch reports.
//!
//! macOS runs its own trackpad driver on these reports, so its gestures work unchanged.

#![no_std]

mod clock;
mod encoder;
mod force;
mod report;
mod shape;

pub use encoder::{Encoder, MAX_REPORTS_PER_FRAME, Reports};
pub use report::{MAX_REPORT_LEN, Report};

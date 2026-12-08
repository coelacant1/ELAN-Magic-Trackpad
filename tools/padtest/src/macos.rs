//! macOS's own decoding of the emulated Magic Trackpad 2, and the cursor position.
//!
//! The private `MultitouchSupport` framework reports every trackpad's contacts. On other
//! systems nothing is found.

#[cfg(target_os = "macos")]
mod ffi;

#[cfg(target_os = "macos")]
pub use ffi::{cursor, scan};

/// The `MultitouchSupport` family ID of the Magic Trackpad 2.
pub const OUR_FAMILY: i32 = 129;

pub const SUPPORTED: bool = cfg!(target_os = "macos");

#[cfg(not(target_os = "macos"))]
pub fn scan(
    _tx: &std::sync::mpsc::SyncSender<crate::events::Event>,
) -> Vec<crate::events::MacDevice> {
    Vec::new()
}

#[cfg(not(target_os = "macos"))]
pub fn cursor() -> Option<(f64, f64)> {
    None
}

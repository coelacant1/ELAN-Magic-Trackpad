//! Keeps injected touches from acting on the desktop while the selftest runs.
//!
//! The cursor is decoupled from pointer motion, which needs no permission. With Accessibility
//! permission an event tap also blocks clicks, scrolls and gestures, and counts them. Dropping
//! the shield, or `release_for_exit` from a signal handler, couples the cursor again.

#[cfg(target_os = "macos")]
mod ffi;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};

#[derive(Default)]
pub struct Counts {
    pub pointer: AtomicU32,
    pub scroll: AtomicU32,
    pub gesture: AtomicU32,
}

impl Counts {
    /// Returns and clears the pointer, scroll and gesture counts.
    pub fn take(&self) -> (u32, u32, u32) {
        let take = |count: &AtomicU32| count.swap(0, Ordering::Relaxed);
        (take(&self.pointer), take(&self.scroll), take(&self.gesture))
    }
}

/// Becomes true at exit, so the cursor is not held again.
static EXITING: Mutex<bool> = Mutex::new(false);

/// Couples or decouples the cursor; returns false if the system refused.
fn set_cursor_held(held: bool) -> bool {
    #[cfg(target_os = "macos")]
    return ffi::set_cursor_held(held);
    #[cfg(not(target_os = "macos"))]
    !held
}

fn release_cursor() {
    if !set_cursor_held(false) {
        eprintln!("padtest: could not release the cursor. If it stays frozen, log out.");
    }
}

/// Holds the cursor until dropped.
struct CursorHold;

impl CursorHold {
    fn new() -> Option<Self> {
        let exiting = EXITING.lock().unwrap_or_else(PoisonError::into_inner);
        // build the guard only once held because dropping one releases the cursor
        if *exiting || !set_cursor_held(true) {
            return None;
        }
        Some(Self)
    }
}

impl Drop for CursorHold {
    fn drop(&mut self) {
        release_cursor();
    }
}

/// Releases the cursor for a handler that exits without running destructors.
pub fn release_for_exit() {
    let mut exiting = EXITING.lock().unwrap_or_else(PoisonError::into_inner);
    *exiting = true;
    release_cursor();
}

pub struct Shield {
    pub counts: Arc<Counts>,
    // fields drop in order: release the cursor before stopping the tap
    _cursor: CursorHold,
    #[cfg(target_os = "macos")]
    tap: Option<ffi::Tap>,
}

impl Shield {
    pub fn raise() -> Result<Self, String> {
        let counts = Arc::new(Counts::default());
        let cursor = CursorHold::new().ok_or("cannot hold the cursor still")?;
        Ok(Self {
            #[cfg(target_os = "macos")]
            tap: ffi::Tap::start(counts.clone()),
            counts,
            _cursor: cursor,
        })
    }

    /// Returns false without Accessibility permission: only the cursor is held.
    pub fn swallowing(&self) -> bool {
        #[cfg(target_os = "macos")]
        return self.tap.is_some();
        #[cfg(not(target_os = "macos"))]
        false
    }
}

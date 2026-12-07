//! Gesture engine for hosts that take only mouse and keyboard input.
//!
//! The gestures and their tuning are modeled on the Windows Precision Touchpad defaults of a
//! Dell XPS. Thumb, edge, jump and clickfinger handling follow libinput
//! (`evdev-mt-touchpad*.c`, `filter-touchpad.c`).

#![no_std]

mod engine;
mod holds;

pub use engine::Engine;
pub use holds::{CornerHold, EscapeHatch};

/// Bits of [`MouseReport::buttons`].
pub mod buttons {
    pub const LEFT: u8 = 1;
    pub const RIGHT: u8 = 2;
    pub const MIDDLE: u8 = 4;
}

/// Holds the settings that depend on the host.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    /// Applies the Windows pointer curve; turn the host's own off with it.
    pub acceleration: bool,
    /// Pans left for fingers moving right, as Windows does.
    pub scroll_invert_x: bool,
    /// Turns the wheel up for fingers moving down, as Windows does.
    pub scroll_invert_y: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            acceleration: true,
            scroll_invert_x: false,
            scroll_invert_y: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MouseReport {
    pub buttons: u8,
    pub dx: i16,
    pub dy: i16,
    pub wheel: i8,
    pub pan: i8,
}

/// Names follow the touchpad gesture settings of Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    TaskView,
    ShowDesktop,
    /// Brings in the desktop on the right (four fingers left).
    NextDesktop,
    PreviousDesktop,
    /// Holds the switcher's modifier until [`Shortcut::AppSwitcherCommit`].
    AppSwitcherOpen,
    AppSwitcherNext,
    AppSwitcherPrevious,
    AppSwitcherCommit,
    ZoomIn,
    ZoomOut,
    Search,
    Notifications,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Mouse(MouseReport),
    Shortcut(Shortcut),
}

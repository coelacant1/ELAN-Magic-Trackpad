//! What the serial reader and the macOS listener report to the model.

use std::sync::mpsc::{self, Receiver, SyncSender};

/// Bounds the events waiting for the model (several seconds of reports).
const QUEUE_LEN: usize = 4096;
const MT_STATE_MAKE_TOUCH: i32 = 3;
const MT_STATE_TOUCHING: i32 = 4;

#[derive(Debug)]
pub enum Event {
    SerialOpen(String),
    SerialStatus(String),
    Line(String),
    MacDevices(Vec<MacDevice>),
    // only the macOS listener builds frames
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    MacFrame(MacFrame),
}

/// The receiving end of the event queue.
pub struct Link {
    pub rx: Receiver<Event>,
}

impl Link {
    /// Takes the waiting events, at most one queue's worth.
    pub fn waiting(&self) -> impl Iterator<Item = Event> + '_ {
        self.rx.try_iter().take(QUEUE_LEN)
    }
}

pub fn queue() -> (SyncSender<Event>, Receiver<Event>) {
    mpsc::sync_channel(QUEUE_LEN)
}

#[derive(Debug, Clone, PartialEq)]
pub struct MacDevice {
    pub device_id: u64,
    pub family: i32,
    pub built_in: bool,
    pub surface_mm: Option<(f64, f64)>,
    pub ours: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct MacFinger {
    pub state: i32,
}

impl MacFinger {
    pub fn touching(&self) -> bool {
        matches!(self.state, MT_STATE_MAKE_TOUCH | MT_STATE_TOUCHING)
    }
}

#[derive(Debug, Clone)]
pub struct MacFrame {
    pub family: i32,
    pub fingers: Vec<MacFinger>,
}

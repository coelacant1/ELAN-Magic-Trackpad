//! Queues the personality's input reports for the connection.

use bridge_core::ReportSink;
use bridge_core::mousekb::{REPORT_ID_KEYBOARD, REPORT_ID_MOUSE};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_time::{Duration, with_timeout};
use usb_support::DeviceState;

use crate::table::MAX_INPUT_LEN;

const QUEUE_LEN: usize = 8;
const SEND_TIMEOUT: Duration = Duration::from_millis(50);

/// Holds one input report, report ID first.
pub type InputReport = heapless::Vec<u8, MAX_INPUT_LEN>;
/// The transport clears it on disconnect because reports belong to one host.
pub type InputQueue = Channel<CriticalSectionRawMutex, InputReport, QUEUE_LEN>;

/// Accepts reports while a host is connected and awake.
pub struct GattSink<'d> {
    queue: &'d InputQueue,
    device: &'d DeviceState,
    mouse_keyboard_ids: Option<(u8, u8)>,
}

impl<'d> GattSink<'d> {
    pub fn new(queue: &'d InputQueue, device: &'d DeviceState) -> Self {
        Self {
            queue,
            device,
            mouse_keyboard_ids: None,
        }
    }

    /// Renumbers mouse and keyboard reports to the table's IDs.
    pub fn with_mouse_keyboard_ids(mut self, ids: Option<(u8, u8)>) -> Self {
        self.mouse_keyboard_ids = ids;
        self
    }
}

impl ReportSink for GattSink<'_> {
    async fn send(&mut self, report: &[u8]) -> bool {
        if !self.device.is_configured() || self.device.is_suspended() {
            return false;
        }
        let Ok(mut report) = InputReport::from_slice(report) else {
            return false;
        };
        if let (Some((mouse, keyboard)), Some(id)) = (self.mouse_keyboard_ids, report.first_mut()) {
            *id = match *id {
                REPORT_ID_MOUSE => mouse,
                REPORT_ID_KEYBOARD => keyboard,
                other => other,
            };
        }
        with_timeout(SEND_TIMEOUT, self.queue.send(report))
            .await
            .is_ok()
    }
}

//! The host's feature requests on the touchpad interface.

use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use embassy_usb::class::hid::{ReportId, RequestHandler};
use embassy_usb::control::OutResponse;
use hid_descriptor::Field;
use pad_service::{Link, MAX_FEATURE, PadInfo};

/// The Input Mode value that selects Precision Touchpad reports.
const INPUT_MODE_TOUCHPAD: u8 = 3;

/// Records what the host has done on the touchpad interface.
pub struct Observations {
    host_input_mode: AtomicU8,
    uses_features: AtomicBool,
}

impl Observations {
    pub const fn new() -> Self {
        Self {
            host_input_mode: AtomicU8::new(0),
            uses_features: AtomicBool::new(false),
        }
    }

    pub(crate) fn host_drives_touchpad(&self) -> bool {
        self.host_input_mode.load(Ordering::Relaxed) == INPUT_MODE_TOUCHPAD
    }

    pub(crate) fn host_uses_features(&self) -> bool {
        self.uses_features.load(Ordering::Relaxed)
    }

    pub(crate) fn reset(&self) {
        self.host_input_mode.store(0, Ordering::Relaxed);
        self.uses_features.store(false, Ordering::Relaxed);
    }
}

impl Default for Observations {
    fn default() -> Self {
        Self::new()
    }
}

/// Answers the host's feature requests from the pad service's cache.
pub struct Requests<'d> {
    link: &'d Link,
    input_mode: Option<Field>,
    observations: &'d Observations,
}

impl<'d> Requests<'d> {
    /// `observations` must be the ones the personality runs with.
    pub fn new(link: &'d Link, pad: &PadInfo, observations: &'d Observations) -> Self {
        Self {
            link,
            input_mode: pad.layout.input_mode,
            observations,
        }
    }

    fn input_mode_in(&self, report_id: u8) -> Option<Field> {
        self.input_mode.filter(|mode| mode.report_id == report_id)
    }

    /// Answers GET_REPORT: fills `buf` with the report ID, then the payload.
    pub fn get_feature(&mut self, id: u8, buf: &mut [u8]) -> Option<usize> {
        self.observations
            .uses_features
            .store(true, Ordering::Relaxed);
        let (head, payload) = buf.split_first_mut()?;
        *head = id;
        let len = self.link.read_feature(id, payload)?;
        if let Some(mode) = self.input_mode_in(id) {
            // answer with the host's mode because the pad stays in touchpad mode
            let host_mode = self.observations.host_input_mode.load(Ordering::Relaxed);
            mode.set(&mut payload[..len], host_mode.into());
        }
        log::debug!("ptp: GET feature {id} -> {} bytes", len + 1);
        Some(len + 1)
    }

    /// Handles SET_REPORT for a payload without report ID.
    ///
    /// Returns false if the pad service refuses the report.
    pub fn set_feature(&mut self, id: u8, payload: &[u8]) -> bool {
        self.observations
            .uses_features
            .store(true, Ordering::Relaxed);
        let Some(mode) = self.input_mode_in(id) else {
            return self.link.write_feature(id, payload);
        };
        let Ok(mut report) = heapless::Vec::<u8, MAX_FEATURE>::from_slice(payload) else {
            return false;
        };
        let host_mode = mode.get(&report) as u8;
        // keep the pad in touchpad mode because the gesture engine needs contacts
        mode.set(&mut report, INPUT_MODE_TOUCHPAD.into());
        let accepted = self.link.write_feature(id, &report);
        if accepted {
            log::info!("ptp: host input mode {host_mode}");
            self.observations
                .host_input_mode
                .store(host_mode, Ordering::Relaxed);
        }
        accepted
    }
}

impl RequestHandler for Requests<'_> {
    fn get_report(&mut self, id: ReportId, buf: &mut [u8]) -> Option<usize> {
        let ReportId::Feature(id) = id else {
            return None;
        };
        self.get_feature(id, buf)
    }

    fn set_report(&mut self, id: ReportId, data: &[u8]) -> OutResponse {
        let ReportId::Feature(id) = id else {
            return OutResponse::Accepted;
        };
        match self.set_feature(id, without_report_id(id, data)) {
            true => OutResponse::Accepted,
            false => OutResponse::Rejected,
        }
    }
}

/// Drops the report ID that starts a USB report with IDs.
fn without_report_id(id: u8, data: &[u8]) -> &[u8] {
    match data.split_first() {
        Some((&first, payload)) if id != 0 && first == id => payload,
        _ => data,
    }
}

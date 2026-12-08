//! The host's control requests on the three interfaces.

use core::sync::atomic::{AtomicBool, Ordering};

use embassy_usb::class::hid::{ReportId, RequestHandler};
use embassy_usb::control::OutResponse;

use crate::descriptors::{BATTERY_REPORT, BATTERY_REPORT_ID};
use crate::features::{Features, Surface};

const HAPTIC_OUTPUT_REPORT: u8 = 0x53;
const HAPTIC_FEATURE_REPORTS: [u8; 2] = [0x22, 0x23];

/// Records whether the host has used a feature report, as macOS does.
pub struct Handshake {
    started: AtomicBool,
}

impl Handshake {
    pub const fn new() -> Self {
        Self {
            started: AtomicBool::new(false),
        }
    }

    pub(crate) fn has_started(&self) -> bool {
        self.started.load(Ordering::Relaxed)
    }
}

impl Default for Handshake {
    fn default() -> Self {
        Self::new()
    }
}

/// Answers the feature requests on the multitouch interface.
pub struct Requests<'d> {
    features: Features,
    handshake: &'d Handshake,
}

impl<'d> Requests<'d> {
    /// `handshake` must be the one the personality runs with.
    pub fn new(surface: Surface, handshake: &'d Handshake) -> Self {
        Self {
            features: Features::new(surface),
            handshake,
        }
    }

    /// Answers GET_REPORT: fills `buf` with the report ID, then the payload.
    pub fn get_feature(&mut self, id: u8, buf: &mut [u8]) -> Option<usize> {
        self.handshake.started.store(true, Ordering::Relaxed);
        let len = self.features.get(id, buf);
        log::info!("mt2: GET feature 0x{id:02x} -> {len:?}");
        len
    }

    /// Handles SET_REPORT; `data` starts with the report ID.
    pub fn set_feature(&mut self, id: u8, data: &[u8]) {
        self.handshake.started.store(true, Ordering::Relaxed);
        log::info!("mt2: SET feature 0x{id:02x} {data:02x?}");
        self.features.set(id, data);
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
        if let ReportId::Feature(id) = id {
            self.set_feature(id, data);
        }
        OutResponse::Accepted
    }
}

/// Answers the battery poll and refuses every write.
pub(crate) struct DeviceManagementRequests;

impl RequestHandler for DeviceManagementRequests {
    fn get_report(&mut self, id: ReportId, buf: &mut [u8]) -> Option<usize> {
        let len = match id {
            ReportId::In(BATTERY_REPORT_ID) => {
                let report = buf.get_mut(..BATTERY_REPORT.len())?;
                report.copy_from_slice(&BATTERY_REPORT);
                Some(BATTERY_REPORT.len())
            }
            _ => None,
        };
        log::debug!("mt2 device management: GET {id:?} -> {len:?}");
        len
    }

    fn set_report(&mut self, id: ReportId, data: &[u8]) -> OutResponse {
        log::info!("mt2 device management: SET {id:?} {data:02x?} (refused)");
        OutResponse::Rejected
    }
}

/// Accepts the haptic reports and does nothing with them.
pub(crate) struct ActuatorRequests;

impl RequestHandler for ActuatorRequests {
    fn set_report(&mut self, id: ReportId, data: &[u8]) -> OutResponse {
        let is_haptic = match id {
            ReportId::Out(id) => id == HAPTIC_OUTPUT_REPORT,
            ReportId::Feature(id) => HAPTIC_FEATURE_REPORTS.contains(&id),
            ReportId::In(_) => false,
        };
        let len = data.len();
        log::debug!("mt2 actuator: SET {id:?} {len} bytes, haptic: {is_haptic}");
        match is_haptic {
            true => OutResponse::Accepted,
            false => OutResponse::Rejected,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK_KEY_REPORT: u8 = 0x91;

    #[test]
    fn device_management_answers_the_battery_poll_and_refuses_writes() {
        let mut requests = DeviceManagementRequests;
        let mut buf = [0; 8];
        let battery = ReportId::In(BATTERY_REPORT_ID);
        assert_eq!(requests.get_report(battery, &mut buf), Some(3));
        assert_eq!(buf[..3], [0x90, 0x05, 0x64]);
        assert_eq!(requests.get_report(battery, &mut buf[..2]), None);
        let feature = ReportId::Feature(BATTERY_REPORT_ID);
        assert_eq!(requests.get_report(feature, &mut buf), None);
        for id in [feature, ReportId::Out(LINK_KEY_REPORT)] {
            let response = requests.set_report(id, &[0; 8]);
            assert!(matches!(response, OutResponse::Rejected));
        }
    }

    #[test]
    fn actuator_accepts_only_the_haptic_reports() {
        let mut requests = ActuatorRequests;
        let mut accepts = |id| matches!(requests.set_report(id, &[0; 4]), OutResponse::Accepted);
        assert!(accepts(ReportId::Out(HAPTIC_OUTPUT_REPORT)));
        assert!(accepts(ReportId::Feature(0x22)));
        assert!(accepts(ReportId::Feature(0x23)));
        assert!(!accepts(ReportId::Feature(HAPTIC_OUTPUT_REPORT)));
        assert!(!accepts(ReportId::Out(0x22)));
    }
}

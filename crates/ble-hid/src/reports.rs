//! The host's GET and SET_REPORT, which GATT carries without the report ID.

use hid_descriptor::{PtpLayout, ReportKind};
use pad_service::{MAX_FEATURE, PadInfo};
use personality_magic_trackpad::{self as magic_trackpad, BATTERY_REPORT};
use personality_ptp as ptp;

pub trait Reports {
    /// Fills `buf` with the report ID, then the payload; returns the length.
    fn get_feature(&mut self, id: u8, buf: &mut [u8]) -> Option<usize>;

    /// Handles a write of `data`; returns false to refuse it.
    fn set_feature(&mut self, id: u8, data: &[u8]) -> bool;

    /// Answers a read of an input report that holds a value.
    fn get_input(&mut self, _id: u8, _buf: &mut [u8]) -> Option<usize> {
        None
    }
}

pub struct PtpReports<'d> {
    requests: ptp::Requests<'d>,
    layout: &'d PtpLayout,
}

impl<'d> PtpReports<'d> {
    pub fn new(requests: ptp::Requests<'d>, pad: &'d PadInfo) -> Self {
        Self {
            requests,
            layout: &pad.layout,
        }
    }

    /// Drops a report ID that a host put before a whole payload.
    ///
    /// The ID alone proves nothing, because input mode 3 is also report 3 on the ELAN pad.
    fn payload<'a>(&self, id: u8, data: &'a [u8]) -> &'a [u8] {
        let declared = self.layout.report_len(ReportKind::Feature, id);
        match data.split_first() {
            Some((&first, rest)) if first == id && rest.len() == declared => rest,
            _ => data,
        }
    }
}

impl Reports for PtpReports<'_> {
    fn get_feature(&mut self, id: u8, buf: &mut [u8]) -> Option<usize> {
        self.requests.get_feature(id, buf)
    }

    fn set_feature(&mut self, id: u8, data: &[u8]) -> bool {
        let payload = self.payload(id, data);
        self.requests.set_feature(id, payload)
    }
}

pub struct MagicTrackpadReports<'d>(pub magic_trackpad::Requests<'d>);

impl Reports for MagicTrackpadReports<'_> {
    fn get_feature(&mut self, id: u8, buf: &mut [u8]) -> Option<usize> {
        self.0.get_feature(id, buf)
    }

    fn set_feature(&mut self, id: u8, data: &[u8]) -> bool {
        // the personality expects the report ID first, as USB sends it
        let mut with_id = [0u8; MAX_FEATURE + 1];
        let len = data.len().min(MAX_FEATURE);
        with_id[0] = id;
        with_id[1..=len].copy_from_slice(&data[..len]);
        self.0.set_feature(id, &with_id[..=len]);
        true
    }

    fn get_input(&mut self, id: u8, buf: &mut [u8]) -> Option<usize> {
        if id != BATTERY_REPORT[0] {
            return None;
        }
        let report = buf.get_mut(..BATTERY_REPORT.len())?;
        report.copy_from_slice(&BATTERY_REPORT);
        Some(BATTERY_REPORT.len())
    }
}

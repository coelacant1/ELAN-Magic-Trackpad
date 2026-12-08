//! Decides the answer to a host's read or write of an attribute.

use pad_service::MAX_FEATURE;
use usb_support::DeviceState;

use crate::{Hid, Reports, Table};

/// The HID Control Point value for suspend (HIDS 1.0).
const CONTROL_POINT_SUSPEND: u8 = 0;

/// Says how the transport must answer a write.
#[derive(Debug, PartialEq, Eq)]
pub enum WriteReply {
    /// Accept, and let the table take the value.
    Store,
    /// Accept without changing the table.
    Discard,
    Reject,
}

/// Connects the table's report handles to a personality.
pub struct Attributes<'a, R: Reports> {
    pub hid: &'a Hid,
    pub reports: R,
    pub device: &'a DeviceState,
}

impl<R: Reports> Attributes<'_, R> {
    /// Puts a fresh value in `table`; returns false to reject the read.
    pub fn read(&mut self, table: &Table, handle: u16) -> bool {
        // holds the report ID and the longest payload
        let mut buf = [0u8; MAX_FEATURE + 1];
        let feature = self.hid.feature_at(handle);
        let fresh = match feature {
            Some(id) => self.reports.get_feature(id, &mut buf),
            None => {
                let input = self.hid.input_at(handle);
                input.and_then(|id| self.reports.get_input(id, &mut buf))
            }
        };
        match fresh {
            Some(len) => {
                let payload = buf.get(1..len);
                payload.is_some_and(|payload| table.write(handle, 0, payload).is_ok())
            }
            // serve what the table holds, which a feature does not have
            None => feature.is_none(),
        }
    }

    pub fn write(&mut self, handle: u16, offset: usize, data: &[u8]) -> WriteReply {
        if let Some(id) = self.hid.feature_at(handle) {
            return match offset == 0 && self.reports.set_feature(id, data) {
                true => WriteReply::Discard,
                false => WriteReply::Reject,
            };
        }
        if self.hid.outputs.contains(&handle) {
            return WriteReply::Discard;
        }
        if self.hid.control_points.contains(&handle) {
            let suspend = data.first() == Some(&CONTROL_POINT_SUSPEND);
            let state = if suspend { "suspended" } else { "resumed" };
            log::info!("ble: host {state}");
            self.device.set_suspended(suspend);
        }
        WriteReply::Store
    }
}

use hid_descriptor::{Field, FingerFields, PtpLayout};

use crate::{Contact, Extras, Frame, Geometry};

/// Marks a hybrid continuation report, whose pressure byte is meaningless too.
pub(crate) const SIZE_NOT_MEASURED: u8 = 0xFF;

struct ContactReader {
    geometry: Geometry,
    extras: Extras,
}

impl ContactReader {
    /// Returns nothing for a lifted finger.
    fn read(&self, finger: &FingerFields, data: &[u8], fallback_id: usize) -> Option<Contact> {
        let get = |field: Option<Field>| field.map(|field| field.get(data));
        if get(finger.tip) == Some(0) {
            return None;
        }
        let (x_mm, y_mm) = self.geometry.to_mm(get(finger.x)?, get(finger.y)?);
        let raw_size = get(self.extras.size).map(|raw| raw as u8);
        let measured_size = raw_size.filter(|&raw| raw != SIZE_NOT_MEASURED);
        Some(Contact {
            id: get(finger.contact_id).map_or(fallback_id as u8, |id| id as u8),
            x_mm,
            y_mm,
            confident: get(finger.confidence) != Some(0),
            pressure: measured_size
                .and(get(self.extras.pressure))
                .map(|raw| raw as u8),
            size: measured_size.map(|raw| (raw & 0x0F, raw >> 4)),
        })
    }
}

/// Joins the reports of one scan into a frame.
pub struct FrameAssembler {
    layout: PtpLayout,
    reader: ContactReader,
    pending: Frame,
    expected: usize,
    received: usize,
}

impl FrameAssembler {
    /// Returns nothing unless the layout is a touchpad's.
    pub fn new(layout: PtpLayout, extras: Extras, fallback_width_mm: f32) -> Option<Self> {
        if !layout.is_touchpad() {
            return None;
        }
        let first = layout.fingers.first()?;
        let geometry = Geometry::from_fields(&first.x?, &first.y?, fallback_width_mm);
        let reader = ContactReader { geometry, extras };
        Some(Self {
            layout,
            reader,
            pending: Frame::default(),
            expected: 0,
            received: 0,
        })
    }

    pub fn geometry(&self) -> &Geometry {
        &self.reader.geometry
    }

    /// Returns a frame once all of its contacts have arrived.
    pub fn push(&mut self, report: &[u8]) -> Option<Frame> {
        let layout = &self.layout;
        let (id, data) = match layout.uses_report_ids {
            true => report.split_first().map(|(&id, data)| (id, data))?,
            false => (0, report),
        };
        if Some(id) != layout.touch_report_id {
            return None;
        }
        let scan_time = layout.scan_time.map(|field| field.get(data) as u16);
        let count = layout
            .contact_count
            .map(|field| field.get(data).max(0) as usize);
        let slots = layout.fingers.len();
        // hybrid mode: the first report carries the count, the rest carry 0
        let is_continuation = count == Some(0) && self.received < self.expected;
        // start over at a new scan time because the old frame's incomplete
        let is_same_scan = scan_time.is_none() || scan_time == self.pending.scan_time_100us;
        if !(is_continuation && is_same_scan) {
            self.pending.contacts.clear();
            self.received = 0;
            self.expected = if is_continuation {
                slots
            } else {
                count.unwrap_or(slots)
            };
        }
        for finger in layout.fingers.iter().take(self.expected - self.received) {
            if let Some(contact) = self.reader.read(finger, data, self.received) {
                // drop contacts past MAX_FINGERS because the count field can claim more
                let _ = self.pending.contacts.push(contact);
            }
            self.received += 1;
        }
        self.pending.button = layout.buttons[0].is_some_and(|field| field.get(data) != 0);
        self.pending.scan_time_100us = scan_time;
        if self.received < self.expected {
            return None;
        }
        self.expected = 0;
        self.received = 0;
        Some(core::mem::take(&mut self.pending))
    }
}

//! Tracks the contacts last reported to the host as touching, to lift them after a gap.
//!
//! Windows has no timeout for a contact that stops being reported, so the device must report
//! tip = 0. Reports can be lost to a full queue, a suspend or a write that timed out. After
//! that, the personality sends the tip-up reports built here.
//!
//! In a hybrid report only the first `contact count` slots are valid. A count of 0 marks a
//! continuation report with one slot. The scan time counts 100 us and wraps at 16 bits.

use heapless::Vec;
use hid_descriptor::{Field, FingerFields, MAX_FINGERS, PtpLayout, ReportKind, set_if_present};
use pad_service::RawReport;

/// Advances the scan time by 10 ms.
const LIFT_SCAN_TIME_STEP: i32 = 100;
const SCAN_TIME_MASK: i32 = 0xFFFF;
const GUARDED_ID_COUNT: i32 = u16::BITS as i32;

pub(crate) type Lifts = Vec<RawReport, MAX_FINGERS>;

#[derive(Clone, Copy)]
struct Slot {
    tip: Field,
    contact_id: Field,
    confidence: Option<Field>,
    x: Option<Field>,
    y: Option<Field>,
}

impl Slot {
    fn new(finger: &FingerFields) -> Option<Self> {
        Some(Self {
            tip: finger.tip?,
            contact_id: finger.contact_id?,
            confidence: finger.confidence,
            x: finger.x,
            y: finger.y,
        })
    }
}

#[derive(Clone, Copy)]
struct Contact {
    id: i32,
    x: i32,
    y: i32,
}

pub(crate) struct ContactTracker {
    report_id: u8,
    /// Counts the report ID bytes: 1 with IDs, else 0.
    id_len: usize,
    /// Holds a touch report with every field zero.
    blank: RawReport,
    slots: Vec<Slot, MAX_FINGERS>,
    contact_count: Option<Field>,
    scan_time: Option<Field>,
    last_scan_time: i32,
    /// Lists the contacts last reported to the host as down.
    active: Vec<Contact, MAX_FINGERS>,
    /// Marks the contact IDs, modulo 16, that started under a palm.
    guarded_ids: u16,
}

impl ContactTracker {
    /// Returns nothing for a pad whose lifts can't be built.
    ///
    /// Every finger needs a tip switch and a contact ID, and the report must fit.
    pub(crate) fn new(layout: &PtpLayout) -> Option<Self> {
        let report_id = layout.touch_report_id?;
        let id_len = usize::from(layout.uses_report_ids);
        let data_len = layout.report_len(ReportKind::Input, report_id);
        let mut blank = RawReport::new();
        blank.resize(id_len + data_len, 0).ok()?;
        blank[..id_len].fill(report_id);
        let slots: Option<Vec<Slot, MAX_FINGERS>> = layout.fingers.iter().map(Slot::new).collect();
        Some(Self {
            report_id,
            id_len,
            blank,
            slots: slots.filter(|slots| !slots.is_empty())?,
            contact_count: layout.contact_count,
            scan_time: layout.scan_time,
            last_scan_time: 0,
            active: Vec::new(),
            guarded_ids: 0,
        })
    }

    /// Forgets the contacts and the palm guard, for a new host.
    pub(crate) fn reset(&mut self) {
        self.active.clear();
        self.guarded_ids = 0;
    }

    /// Clears the confidence of contacts that start while `palm` is set, until they lift.
    ///
    /// The host's own palm rejection then drops them. Call `guard` on each report before
    /// [`Self::observe`].
    pub(crate) fn guard(&mut self, report: &mut [u8], palm: bool) {
        let Some(offset) = self.fields_offset(report) else {
            return;
        };
        let data = &mut report[offset..];
        for slot in self.slots.iter().take(self.valid_slots(data)) {
            let id = slot.contact_id.get(data);
            let bit = 1 << id.rem_euclid(GUARDED_ID_COUNT);
            if slot.tip.get(data) == 0 {
                self.guarded_ids &= !bit;
                continue;
            }
            let starts = !self.active.iter().any(|contact| contact.id == id);
            if starts && palm {
                self.guarded_ids |= bit;
            }
            if let Some(confidence) = slot.confidence.filter(|_| self.guarded_ids & bit != 0) {
                confidence.set(data, 0);
            }
        }
    }

    /// Takes a report the host received.
    pub(crate) fn observe(&mut self, report: &[u8]) {
        let Some(offset) = self.fields_offset(report) else {
            return;
        };
        let data = &report[offset..];
        if let Some(scan_time) = self.scan_time {
            self.last_scan_time = scan_time.get(data);
        }
        for slot in self.slots.iter().take(self.valid_slots(data)) {
            let get = |field: Option<Field>| field.map_or(0, |field| field.get(data));
            let contact = Contact {
                id: slot.contact_id.get(data),
                x: get(slot.x),
                y: get(slot.y),
            };
            let is_touching = slot.tip.get(data) != 0;
            let known = self.active.iter().position(|a| a.id == contact.id);
            match (is_touching, known) {
                (true, Some(at)) => self.active[at] = contact,
                (true, None) => {
                    // drop a contact past MAX_FINGERS, so its lift is never sent
                    let _ = self.active.push(contact);
                }
                (false, Some(at)) => {
                    self.active.swap_remove(at);
                }
                (false, None) => {}
            }
        }
    }

    /// Returns where a touch report's fields start, and nothing for other reports.
    fn fields_offset(&self, report: &[u8]) -> Option<usize> {
        let is_touch_report = self.id_len == 0 || report.first() == Some(&self.report_id);
        is_touch_report.then_some(self.id_len)
    }

    fn valid_slots(&self, data: &[u8]) -> usize {
        match self.contact_count.map(|count| count.get(data)) {
            Some(0) => 1,
            Some(count) => (count.max(0) as usize).min(self.slots.len()),
            None => self.slots.len(),
        }
    }

    /// Returns reports that lift every contact last reported to the host as down.
    ///
    /// Call [`Self::lifts_delivered`] once the host has received them all.
    pub(crate) fn lifts(&self) -> Lifts {
        let total = self.active.len();
        let frame = self.active.chunks(self.slots.len()).enumerate();
        // announce the count in the first report only because hybrid pads do
        frame
            .map(|(n, contacts)| self.lift_report(contacts, if n == 0 { total } else { 0 }))
            .collect()
    }

    pub(crate) fn lifts_delivered(&mut self) {
        self.last_scan_time = self.lift_scan_time();
        self.active.clear();
    }

    fn lift_scan_time(&self) -> i32 {
        self.last_scan_time.wrapping_add(LIFT_SCAN_TIME_STEP) & SCAN_TIME_MASK
    }

    fn lift_report(&self, contacts: &[Contact], contact_count: usize) -> RawReport {
        let mut report = self.blank.clone();
        let data = &mut report[self.id_len..];
        for (slot, contact) in self.slots.iter().zip(contacts) {
            set_if_present(slot.confidence, data, 1);
            slot.tip.set(data, 0);
            slot.contact_id.set(data, contact.id);
            set_if_present(slot.x, data, contact.x);
            set_if_present(slot.y, data, contact.y);
        }
        set_if_present(self.contact_count, data, contact_count as i32);
        set_if_present(self.scan_time, data, self.lift_scan_time());
        report
    }
}

#[cfg(test)]
mod tests {
    use fixtures::elan_report_descriptor;

    use super::*;

    const TOUCH_REPORT: u8 = 4;
    const SCAN_TIME_BEFORE_WRAP: i32 = 0xFFF0;

    fn layout() -> PtpLayout {
        hid_descriptor::parse(&elan_report_descriptor()).unwrap()
    }

    /// Builds a confident contact's report; its x tells the contacts apart.
    fn report(layout: &PtpLayout, id: i32, tip: bool, contact_count: i32) -> RawReport {
        let finger = layout.fingers[0];
        let fields = [
            (finger.tip, tip.into()),
            (finger.confidence, 1),
            (finger.contact_id, id),
            (finger.x, 1000 + id),
            (layout.contact_count, contact_count),
            (layout.scan_time, SCAN_TIME_BEFORE_WRAP),
        ];
        let len = 1 + layout.report_len(ReportKind::Input, TOUCH_REPORT);
        let mut report = RawReport::new();
        report.resize(len, 0).unwrap();
        report[0] = TOUCH_REPORT;
        for (field, value) in fields {
            set_if_present(field, &mut report[1..], value);
        }
        report
    }

    #[test]
    fn lifts_form_one_hybrid_frame_after_the_last_scan_time() {
        let layout = layout();
        let mut tracker = ContactTracker::new(&layout).unwrap();
        tracker.observe(&report(&layout, 0, true, 2));
        tracker.observe(&report(&layout, 1, true, 0));

        let lifts = tracker.lifts();
        let read = |field: Option<Field>| [0, 1].map(|n| field.unwrap().get(&lifts[n][1..]));
        let finger = layout.fingers[0];
        assert_eq!(lifts.len(), 2, "the pad reports one contact per report");
        assert_eq!(read(finger.tip), [0, 0]);
        assert_eq!(read(finger.contact_id), [0, 1]);
        assert_eq!(read(finger.x), [1000, 1001]);
        assert_eq!(read(layout.contact_count), [2, 0]);
        let wrapped = SCAN_TIME_BEFORE_WRAP + LIFT_SCAN_TIME_STEP - (SCAN_TIME_MASK + 1);
        assert_eq!(read(layout.scan_time), [wrapped, wrapped]);

        tracker.lifts_delivered();
        assert!(tracker.lifts().is_empty());
    }

    #[test]
    fn lift_scan_time_survives_a_32_bit_field() {
        let mut layout = layout();
        let scan_time = layout.scan_time.map(|field| Field { bits: 32, ..field });
        layout.scan_time = scan_time;
        let mut tracker = ContactTracker::new(&layout).unwrap();
        let mut down = report(&layout, 0, true, 1);
        set_if_present(scan_time, &mut down[1..], i32::MAX);
        tracker.observe(&down);
        let lifts = tracker.lifts();
        let expected = i32::MAX.wrapping_add(LIFT_SCAN_TIME_STEP) & SCAN_TIME_MASK;
        assert_eq!(scan_time.unwrap().get(&lifts[0][1..]), expected);
    }

    #[test]
    fn contact_that_starts_under_a_palm_stays_unconfident_until_it_lifts() {
        let layout = layout();
        let mut tracker = ContactTracker::new(&layout).unwrap();
        let confidence = layout.fingers[0].confidence.unwrap();
        let mut forward = |tip: bool, palm: bool| {
            let mut report = report(&layout, 2, tip, 1);
            tracker.guard(&mut report, palm);
            tracker.observe(&report);
            confidence.get(&report[1..])
        };
        assert_eq!(forward(true, true), 0, "starts under the palm");
        assert_eq!(forward(true, false), 0, "stays guarded once the palm left");
        forward(false, false);
        assert_eq!(forward(true, false), 1, "touches again as a finger");
    }
}

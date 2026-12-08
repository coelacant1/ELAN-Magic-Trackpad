//! Follows the contacts from frame to frame and builds each frame's reports.
//!
//! macOS needs more than the pad's contacts to recognize its gestures:
//!
//! - A contact that lifts gets one record in the stop state at its last position.
//! - When the last contact lifts, VoodooInput's `VoodooInputSimulatorDevice` sends four
//!   reports, and so does the encoder. They are the stop records and then the same report
//!   10 ms later. Next come that report with the first record's type and state cleared, and a
//!   bare header at 20 ms.
//! - A real device keeps sending empty reports after a lift. The tap and drag recognizer
//!   needs them to time a double tap that turns into a drag.
//! - While the button is down or four contacts touch, the confident contact nearest the
//!   user is a thumb (VoodooI2C's rule). That helps pinches of four or five fingers and
//!   drags with a click.

use core::mem;

use heapless::Vec;
use libm::hypotf;
use touch::{Contact, Frame, MAX_FINGERS};

use crate::clock::Clock;
use crate::force::{CLICK_PRESSURE, ForceClick};
use crate::report::{self, Record, Report, Scale, finger, state};
use crate::shape::Shape;

/// Counts the reports that lift the last contact.
pub const MAX_REPORTS_PER_FRAME: usize = 4;
/// Starts a new touch for a contact that moves further between frames.
const JUMP_MM: f32 = 10.0;
const MAX_IDENTIFIER: u8 = 15;
const THUMB_MIN_CONTACTS: usize = 4;
const LIFT_REPEAT_AFTER_MS: u64 = 10;
const LIFT_END_AFTER_MS: u64 = 20;
const IDLE_TAIL_MS: u64 = 250;

pub type Reports = Vec<Report, MAX_REPORTS_PER_FRAME>;

/// A contact the host has a start record for.
#[derive(Clone, Copy)]
struct Track {
    pad_id: u8,
    /// Runs from 1 to `MAX_IDENTIFIER`.
    identifier: u8,
    /// Stays the same until the contact lifts.
    finger_type: u8,
    x_mm: f32,
    y_mm: f32,
    is_new: bool,
}

#[derive(Clone)]
pub struct Encoder {
    scale: Scale,
    tracks: Vec<Track, MAX_FINGERS>,
    next_identifier: u8,
    clock: Clock,
    force_click: ForceClick,
    was_touching: bool,
    /// Holds the time of the last lift while empty reports follow it.
    lift_ms: Option<u64>,
}

impl Encoder {
    pub fn new(width_mm: f32, height_mm: f32) -> Self {
        Self {
            scale: Scale {
                width_mm,
                height_mm,
            },
            tracks: Vec::new(),
            next_identifier: 1,
            clock: Clock::default(),
            force_click: ForceClick::default(),
            was_touching: false,
            lift_ms: None,
        }
    }

    /// Forgets the contacts, for a host that knows none.
    pub fn reset(&mut self) {
        self.tracks.clear();
        self.clock.forget_scan_time();
        self.force_click = ForceClick::default();
        self.was_touching = false;
        self.lift_ms = None;
    }

    /// Restores the contacts of `delivered`, the state before reports the host missed.
    ///
    /// The next frame then stops and starts contacts against what the host has.
    pub fn rewind(&mut self, delivered: &Self) {
        *self = Self {
            clock: self.clock,
            ..delivered.clone()
        };
    }

    /// Returns the reports for one frame; `now_ms` may wrap.
    pub fn encode(&mut self, frame: &Frame, now_ms: u32) -> Reports {
        let ms = self.clock.advance(frame.scan_time_100us, now_ms);
        self.clock.stamp(ms);
        let is_touching = !frame.contacts.is_empty() || frame.button;
        let mut report = report::header(frame.button, is_touching, ms);
        self.stop_lost_tracks(&mut report, frame);
        self.start_new_tracks(frame);
        self.push_contacts(&mut report, frame, ms);

        let was_touching = mem::replace(&mut self.was_touching, is_touching);
        if is_touching {
            return Reports::from_iter([report]);
        }
        if !was_touching && !report::has_records(&report) {
            return Reports::new();
        }
        self.clock.stamp(ms + LIFT_END_AFTER_MS);
        self.lift_ms = Some(ms);
        lift_reports(report, ms)
    }

    /// Stops the contacts that disappeared or jumped, at their last position.
    fn stop_lost_tracks(&mut self, report: &mut Report, frame: &Frame) {
        let mut index = 0;
        while let Some(&track) = self.tracks.get(index) {
            let is_kept = frame.contacts.iter().any(|contact| {
                let moved_mm = hypotf(contact.x_mm - track.x_mm, contact.y_mm - track.y_mm);
                contact.id == track.pad_id && moved_mm <= JUMP_MM
            });
            if is_kept {
                index += 1;
                continue;
            }
            let (x, y) = self.scale.units(track.x_mm, track.y_mm);
            let stop = Record {
                identifier: track.identifier,
                x,
                y,
                finger_type: track.finger_type,
                state: state::STOP,
                shape: Shape::LIFTED,
            };
            report::push_record(report, &stop);
            self.tracks.swap_remove(index);
        }
    }

    /// Gives each new contact an identifier and the lowest free finger type.
    fn start_new_tracks(&mut self, frame: &Frame) {
        for contact in &frame.contacts {
            if self.tracks.iter().any(|track| track.pad_id == contact.id) {
                continue;
            }
            let is_free = |finger_type: &u8| {
                let mut tracks = self.tracks.iter();
                !tracks.any(|track| track.finger_type == *finger_type)
            };
            let finger_type = finger::POOL.into_iter().find(is_free);
            let track = Track {
                pad_id: contact.id,
                identifier: self.free_identifier(),
                finger_type: finger_type.unwrap_or(finger::UNDEFINED),
                x_mm: contact.x_mm,
                y_mm: contact.y_mm,
                is_new: true,
            };
            // cannot fail because only the frame's contacts have tracks
            let _ = self.tracks.push(track);
        }
    }

    /// Takes identifiers in turn, skipping those in use.
    fn free_identifier(&mut self) -> u8 {
        for _ in 0..MAX_IDENTIFIER {
            let identifier = self.next_identifier;
            self.next_identifier = identifier % MAX_IDENTIFIER + 1;
            if !self
                .tracks
                .iter()
                .any(|track| track.identifier == identifier)
            {
                return identifier;
            }
        }
        self.next_identifier
    }

    fn push_contacts(&mut self, report: &mut Report, frame: &Frame, ms: u64) {
        let thumb = thumb_id(frame);
        let force = self.force_click.pressure(frame, ms);
        for (index, contact) in frame.contacts.iter().enumerate() {
            // skip a repeated pad ID because hosts take one record per identifier
            let mut earlier = frame.contacts[..index].iter();
            let is_repeated = earlier.any(|earlier| earlier.id == contact.id);
            let mut tracks = self.tracks.iter_mut();
            let Some(track) = tracks.find(|track| track.pad_id == contact.id && !is_repeated)
            else {
                continue;
            };
            (track.x_mm, track.y_mm) = (contact.x_mm, contact.y_mm);
            let is_thumb = thumb == Some(contact.id);
            let (finger_type, mut shape) = classify(contact, track.finger_type, is_thumb);
            if frame.button && contact.confident {
                shape.pressure = match force {
                    Some((pad_id, pressure)) if pad_id == contact.id => pressure,
                    _ => CLICK_PRESSURE.max(shape.pressure),
                };
            }
            let is_new = mem::take(&mut track.is_new);
            let (x, y) = self.scale.units(contact.x_mm, contact.y_mm);
            let record = Record {
                identifier: track.identifier,
                x,
                y,
                finger_type,
                state: if is_new { state::START } else { state::ACTIVE },
                shape,
            };
            report::push_record(report, &record);
        }
    }

    /// Returns an empty report to send after a lift, for `IDLE_TAIL_MS`.
    pub fn idle_report(&mut self, now_ms: u32) -> Option<Report> {
        let lift_ms = self.lift_ms?;
        if self.was_touching {
            self.lift_ms = None;
            return None;
        }
        let ms = self.clock.advance(None, now_ms);
        if ms.saturating_sub(lift_ms) > IDLE_TAIL_MS {
            self.lift_ms = None;
            return None;
        }
        self.clock.stamp(ms);
        Some(report::header(false, false, ms))
    }
}

/// Returns the reports that end a touch, starting with `lift`.
fn lift_reports(lift: Report, ms: u64) -> Reports {
    let mut repeat = lift.clone();
    report::set_timestamp(&mut repeat, ms + LIFT_REPEAT_AFTER_MS);
    let mut cleared = repeat.clone();
    report::clear_first_type_and_state(&mut cleared);
    let has_records = report::has_records(&lift);
    let end = report::header(false, false, ms + LIFT_END_AFTER_MS);
    [
        Some(lift),
        Some(repeat),
        has_records.then_some(cleared),
        Some(end),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Returns the finger type and shape; a palm keeps its track.
fn classify(contact: &Contact, finger_type: u8, is_thumb: bool) -> (u8, Shape) {
    let measured = Shape::measured(contact);
    if !contact.confident {
        (finger::PALM, Shape::PALM)
    } else if is_thumb {
        (finger::THUMB, measured.unwrap_or(Shape::THUMB))
    } else {
        (finger_type, measured.unwrap_or(Shape::FINGER))
    }
}

/// Returns the pad ID of the contact to report as a thumb.
fn thumb_id(frame: &Frame) -> Option<u8> {
    if !frame.button && frame.contacts.len() < THUMB_MIN_CONTACTS {
        return None;
    }
    let nearest = frame
        .fingers()
        .fold(None::<&Contact>, |nearest, contact| match nearest {
            Some(nearest) if nearest.y_mm >= contact.y_mm => Some(nearest),
            _ => Some(contact),
        });
    nearest.map(|contact| contact.id)
}

//! Taps and tap-and-drag.
//!
//! Contacts that land close together in time form one tap, judged when the last one lifts
//! (as in libinput). A one-finger tap holds the left button for a moment, so a finger that
//! lands again in that time drags.

use super::Engine;
use super::track::{Arrivals, Track};
use crate::Shortcut;
use crate::buttons::{LEFT, RIGHT};

/// Runs from the last finger-down of a tap to its lift.
const TAP_MAX_US: u64 = 180_000;
/// Runs from the first finger-down of a tap to its lift.
const TAP_TOTAL_US: u64 = 300_000;
const TAP_MAX_MOVE_MM: f32 = 1.5;
const TAP_DRAG_US: u64 = 180_000;

#[derive(Default)]
struct Sequence {
    open: bool,
    first_landed_at_us: u64,
    last_landed_at_us: u64,
    max_fingers: usize,
    spoiled: bool,
}

impl Sequence {
    fn in_time(&self, now_us: u64) -> bool {
        now_us.saturating_sub(self.last_landed_at_us) <= TAP_MAX_US
            && now_us.saturating_sub(self.first_landed_at_us) <= TAP_TOTAL_US
    }
}

/// Tracks the left button that a one-finger tap holds down.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Hold {
    #[default]
    Idle,
    WaitingForDrag {
        until_us: u64,
    },
    Dragging {
        since_us: u64,
    },
}

#[derive(Default)]
pub(super) struct Tap {
    sequence: Sequence,
    hold: Hold,
}

impl Tap {
    pub fn spoil(&mut self) {
        self.sequence.spoiled = true;
    }

    pub fn holds_left(&self) -> bool {
        self.hold != Hold::Idle
    }
}

fn moved_too_far(track: &Track) -> bool {
    if track.tap_candidate {
        track.travel_mm() > TAP_MAX_MOVE_MM
    } else {
        track.is_finger() && track.travel_since_tap_started_mm() > TAP_MAX_MOVE_MM
    }
}

impl Engine {
    pub(super) fn update_tap(&mut self, arrivals: Arrivals, now_us: u64) {
        if arrivals.landed {
            self.contacts_landed_for_tap(now_us);
        }
        if self.tap.sequence.open {
            self.judge_tap(arrivals.new_palm, now_us);
        }
        if let Hold::Dragging { since_us } = self.tap.hold {
            let drags = |track: &Track| !track.palm && track.landed_at_us >= since_us;
            if !self.tracks.iter().any(drags) {
                self.release_tap_hold();
            }
        }
    }

    pub(super) fn expire_tap_hold(&mut self, now_us: u64) {
        if let Hold::WaitingForDrag { until_us } = self.tap.hold
            && now_us >= until_us
        {
            self.release_tap_hold();
        }
    }

    fn release_tap_hold(&mut self) {
        self.tap.hold = Hold::Idle;
        self.emit_base_buttons();
    }

    fn contacts_landed_for_tap(&mut self, now_us: u64) {
        let demoted = self.demote_thumbs_beside_fingers();
        let landed_now = |track: &Track| track.tap_candidate && track.landed_at_us == now_us;
        if !self.tracks.iter().any(landed_now) {
            return;
        }
        if !self.tap.sequence.open {
            self.start_tap_sequence(now_us);
            return;
        }
        let candidates = self.tracks.iter().filter(|track| track.tap_candidate);
        let first_landed_at_us = candidates.map(|track| track.landed_at_us).min();
        let sequence = &mut self.tap.sequence;
        // restart the timer with each finger, as libinput does
        sequence.last_landed_at_us = now_us;
        if let Some(first_landed_at_us) = first_landed_at_us
            && demoted
        {
            // time the tap from its fingers because the thumb landed long before
            sequence.first_landed_at_us = sequence.first_landed_at_us.max(first_landed_at_us);
        }
    }

    /// Stops a thumb from tapping once a finger is down.
    fn demote_thumbs_beside_fingers(&mut self) -> bool {
        let any_finger = self.tracks.iter().any(Track::is_finger);
        let mut demoted = false;
        for track in &mut self.tracks {
            if track.tap_candidate && track.thumb && any_finger {
                track.tap_candidate = false;
                demoted = true;
            }
        }
        demoted
    }

    fn start_tap_sequence(&mut self, now_us: u64) {
        self.tap.sequence = Sequence {
            open: true,
            first_landed_at_us: now_us,
            last_landed_at_us: now_us,
            max_fingers: 0,
            spoiled: false,
        };
        for track in &mut self.tracks {
            track.start_tap();
        }
        if let Hold::WaitingForDrag { .. } = self.tap.hold {
            self.tap.hold = Hold::Dragging { since_us: now_us };
        }
    }

    fn judge_tap(&mut self, new_palm: bool, now_us: u64) {
        let moved = self.tracks.iter().any(moved_too_far);
        let candidates = self.tracks.iter().filter(|track| track.tap_candidate);
        let fingers = candidates.count();
        let sequence = &mut self.tap.sequence;
        sequence.spoiled |= moved || new_palm || self.gesture_fired;
        sequence.max_fingers = sequence.max_fingers.max(fingers);
        let valid = !sequence.spoiled && sequence.in_time(now_us);
        if fingers == 0 {
            sequence.open = false;
            let tapped_fingers = if valid { sequence.max_fingers } else { 0 };
            self.tapped(tapped_fingers, now_us);
        } else if !valid {
            sequence.open = false;
            for track in &mut self.tracks {
                track.tap_candidate = false;
            }
        }
    }

    fn tapped(&mut self, fingers: usize, now_us: u64) {
        let dragging = matches!(self.tap.hold, Hold::Dragging { .. });
        if dragging {
            self.release_tap_hold();
        }
        match fingers {
            1 if dragging => self.click(LEFT),
            1 => {
                self.swipe.desktop_shown = false;
                let until_us = now_us.saturating_add(TAP_DRAG_US);
                self.tap.hold = Hold::WaitingForDrag { until_us };
                self.emit_base_buttons();
            }
            2 => self.click(RIGHT),
            3 => self.shortcut(Shortcut::Search),
            4 => self.shortcut(Shortcut::Notifications),
            _ => {}
        }
    }
}

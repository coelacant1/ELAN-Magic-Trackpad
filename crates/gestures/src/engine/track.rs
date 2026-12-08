//! Contacts followed from landing to lift.
//!
//! A track remembers what its contact was on landing. A palm stays a palm. A thumb in the
//! bottom zone and a contact at an edge are ignored until they travel. The zones, the jump
//! limit and their values follow libinput.

use heapless::Vec;
use touch::{Contact, Frame, MAX_FINGERS};

use super::Engine;
use super::xy::Xy;

const THUMB_ZONE_MM: f32 = 12.0;
const THUMB_RELEASE_MM: f32 = 4.0;
const THUMB_NEAR_FINGER_MM: Xy = Xy { x: 35.0, y: 25.0 };
const THUMB_NEAR_FINGER_US: u64 = 100_000;
const SIDE_EDGE_MM: f32 = 8.0;
const TOP_EDGE_MM: f32 = 4.5;
const EDGE_RELEASE_MM: f32 = 5.0;
/// Limits a believable step to this distance per `JUMP_INTERVAL_S`.
const JUMP_MM: f32 = 20.0;
const JUMP_INTERVAL_S: f32 = 0.012;
const REST_MM: f32 = 1.0;
const REST_US: u64 = 300_000;

#[derive(Clone, Copy, Default)]
pub(super) struct Track {
    pub id: u8,
    pub at_mm: Xy,
    /// Holds the movement since the previous frame.
    pub step_mm: Xy,
    start_mm: Xy,
    pub landed_at_us: u64,
    tap_origin_mm: Xy,
    rest_anchor_mm: Xy,
    last_moved_at_us: u64,
    pub thumb: bool,
    pub palm: bool,
    edge: bool,
    pub tap_candidate: bool,
}

impl Track {
    fn landed(contact: &Contact, now_us: u64, pad_mm: Xy) -> Self {
        let at_mm = position(contact);
        let at_side = at_mm.x < SIDE_EDGE_MM || at_mm.x > pad_mm.x - SIDE_EDGE_MM;
        let edge = at_side || at_mm.y < TOP_EDGE_MM;
        Track {
            id: contact.id,
            at_mm,
            start_mm: at_mm,
            landed_at_us: now_us,
            tap_origin_mm: at_mm,
            rest_anchor_mm: at_mm,
            last_moved_at_us: now_us,
            thumb: at_mm.y > pad_mm.y - THUMB_ZONE_MM,
            edge,
            tap_candidate: !edge,
            ..Track::default()
        }
    }

    fn moved_to(&self, contact: &Contact) -> Self {
        let at_mm = position(contact);
        Track {
            at_mm,
            step_mm: at_mm - self.at_mm,
            ..*self
        }
    }

    pub fn travel_mm(&self) -> f32 {
        (self.at_mm - self.start_mm).length()
    }

    pub fn travel_since_tap_started_mm(&self) -> f32 {
        (self.at_mm - self.tap_origin_mm).length()
    }

    pub fn start_tap(&mut self) {
        self.tap_origin_mm = self.at_mm;
    }

    fn usable(&self) -> bool {
        !self.palm && !self.edge
    }

    pub fn is_finger(&self) -> bool {
        self.usable() && !self.thumb
    }

    pub fn is_resting(&self, now_us: u64) -> bool {
        now_us.saturating_sub(self.last_moved_at_us) > REST_US
    }

    fn update_rest_anchor(&mut self, now_us: u64) {
        if (self.at_mm - self.rest_anchor_mm).length() > REST_MM {
            self.rest_anchor_mm = self.at_mm;
            self.last_moved_at_us = now_us;
        }
    }

    fn mark_palm(&mut self) {
        self.palm = true;
        self.tap_candidate = false;
    }

    fn discard_jump(&mut self, max_step_mm: f32) {
        if self.step_mm.length() > max_step_mm {
            self.step_mm = Xy::default();
        }
    }

    /// Counts a thumb or edge contact as a finger once it travels.
    fn release_from_zones(&mut self) {
        let travel_mm = self.travel_mm();
        if travel_mm > THUMB_RELEASE_MM {
            self.thumb = false;
        }
        if self.edge && travel_mm >= EDGE_RELEASE_MM {
            self.edge = false;
            self.tap_candidate = false;
        }
    }
}

fn position(contact: &Contact) -> Xy {
    Xy {
        x: contact.x_mm,
        y: contact.y_mm,
    }
}

/// Tells what a frame added to the tracks.
#[derive(Clone, Copy, Default)]
pub(super) struct Arrivals {
    pub landed: bool,
    pub new_palm: bool,
}

impl Engine {
    pub(super) fn update_tracks(&mut self, frame: &Frame, now_us: u64, dt_s: f32) -> Arrivals {
        let max_step_mm = JUMP_MM * dt_s / JUMP_INTERVAL_S;
        let mut arrivals = Arrivals::default();
        let mut next: Vec<Track, MAX_FINGERS> = Vec::new();
        for contact in &frame.contacts {
            let known = self.tracks.iter().find(|track| track.id == contact.id);
            arrivals.landed |= known.is_none();
            let mut track = match known {
                Some(track) => track.moved_to(contact),
                None => Track::landed(contact, now_us, self.pad_mm),
            };
            if !contact.confident && !track.palm {
                track.mark_palm();
                arrivals.new_palm = true;
            }
            track.discard_jump(max_step_mm);
            // cannot overflow because a frame holds no more contacts than this
            let _ = next.push(track);
        }
        pair_thumbs_with_nearby_fingers(&mut next, now_us);
        for track in &mut next {
            track.release_from_zones();
            track.update_rest_anchor(now_us);
        }
        self.tracks = next;
        arrivals
    }

    /// Returns the contacts that act: no palms or edges, thumbs only alone.
    pub(super) fn active_tracks(&self) -> Vec<Track, MAX_FINGERS> {
        let any_finger = self.tracks.iter().any(Track::is_finger);
        let acts = |track: &&Track| track.usable() && !(track.thumb && any_finger);
        self.tracks.iter().filter(acts).copied().collect()
    }
}

/// Counts a thumb as a finger when it lands with another contact.
fn pair_thumbs_with_nearby_fingers(tracks: &mut [Track], now_us: u64) {
    for landed in 0..tracks.len() {
        if tracks[landed].landed_at_us != now_us || tracks[landed].palm {
            continue;
        }
        for other in 0..tracks.len() {
            let (a, b) = (tracks[landed], tracks[other]);
            if landed == other || b.palm {
                continue;
            }
            let near = (a.at_mm - b.at_mm).within(THUMB_NEAR_FINGER_MM);
            if near || now_us.saturating_sub(b.landed_at_us) < THUMB_NEAR_FINGER_US {
                tracks[landed].thumb = false;
                tracks[other].thumb = false;
            }
        }
    }
}

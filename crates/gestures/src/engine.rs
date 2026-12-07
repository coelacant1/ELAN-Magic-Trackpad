//! Gesture recognition, one touch frame at a time.
//!
//! One finger points. Two scroll, pinch, or point past a resting finger. Three and four
//! swipe. Taps, clicks and scroll momentum run beside them. Times are microseconds on the
//! caller's clock, distances are millimeters.

mod click;
mod outbox;
mod pointer;
mod scroll;
mod swipe;
mod tap;
mod track;
mod two_finger;
mod xy;

use heapless::Vec;
use touch::{Frame, MAX_FINGERS};

use self::outbox::Outbox;
use self::scroll::Momentum;
use self::swipe::Swipe;
use self::tap::Tap;
use self::track::Track;
use self::two_finger::{Mode, TwoFinger};
use self::xy::Xy;
use crate::buttons::LEFT;
use crate::{Config, Output, Shortcut};

const US_PER_S: f32 = 1e6;
const SCAN_TIME_UNIT_S: f32 = 1e-4;
const MIN_FRAME_DT_S: f32 = 0.004;
const MAX_FRAME_DT_S: f32 = 0.1;
const CONTACT_TIMEOUT_US: u64 = 150_000;
/// Holds the pointer still after a lift (a lifting finger smears).
const LIFT_SETTLE_US: u64 = 90_000;

/// Turns touch frames into mouse reports and shortcuts.
pub struct Engine {
    config: Config,
    pad_mm: Xy,
    tracks: Vec<Track, MAX_FINGERS>,
    prev_active_ids: Vec<u8, MAX_FINGERS>,
    last_frame_at_us: u64,
    last_scan_time_100us: Option<u16>,
    button_down: bool,
    /// Stays set while a contact other than palm or thumb is down.
    hand_down: bool,
    /// Stops other gestures until the hand lifts.
    gesture_fired: bool,
    clicked_button: u8,
    click_freeze_until_us: u64,
    lift_settle_until_us: u64,
    pointer_speed_mm_per_s: f32,
    tap: Tap,
    two_finger: TwoFinger,
    swipe: Swipe,
    momentum: Momentum,
    out: Outbox,
}

impl Engine {
    pub fn new(config: Config, width_mm: f32, height_mm: f32) -> Self {
        Self {
            config,
            pad_mm: Xy {
                x: width_mm,
                y: height_mm,
            },
            tracks: Vec::new(),
            prev_active_ids: Vec::new(),
            last_frame_at_us: 0,
            last_scan_time_100us: None,
            button_down: false,
            hand_down: false,
            gesture_fired: false,
            clicked_button: 0,
            click_freeze_until_us: 0,
            lift_settle_until_us: 0,
            pointer_speed_mm_per_s: 0.0,
            tap: Tap::default(),
            two_finger: TwoFinger::default(),
            swipe: Swipe::default(),
            momentum: Momentum::default(),
            out: Outbox::default(),
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn set_config(&mut self, config: Config) {
        self.config = config;
    }

    /// Forgets every contact, releasing the buttons and the app switcher.
    pub fn reset(&mut self) {
        self.commit_switcher();
        let out = core::mem::take(&mut self.out);
        *self = Self::new(self.config, self.pad_mm.x, self.pad_mm.y);
        self.out = out;
        self.out.release_buttons();
    }

    /// Returns the next report for the host, if any is waiting.
    pub fn poll(&mut self) -> Option<Output> {
        self.out.poll()
    }

    /// Takes the pad's next frame; `now_us` comes from any monotonic clock.
    pub fn frame(&mut self, frame: &Frame, now_us: u64) {
        let dt_s = self.frame_dt_s(frame, now_us);
        let arrivals = self.update_tracks(frame, now_us, dt_s);
        if arrivals.landed {
            self.momentum.stop();
        }
        let active = self.active_tracks();
        let mut ids: Vec<u8, MAX_FINGERS> = active.iter().map(|track| track.id).collect();
        ids.sort_unstable();

        let hand_present = self.tracks.iter().any(|track| !track.palm && !track.thumb);
        if hand_present && !self.hand_down {
            self.hand_down = true;
            self.gesture_fired = false;
        }
        if frame.button != self.button_down {
            self.physical_button_changed(frame.button, &active, now_us);
        }
        if ids != self.prev_active_ids {
            self.finger_set_changed(&ids, &active, now_us);
        } else {
            self.apply_motion(&active, dt_s, now_us);
        }
        self.prev_active_ids = ids;
        self.update_tap(arrivals, now_us);
        if !hand_present && self.hand_down {
            self.hand_down = false;
            self.gesture_fired = false;
            self.commit_switcher();
        }
    }

    /// Runs the timers; call it every few milliseconds.
    pub fn tick(&mut self, now_us: u64) {
        let silent_us = now_us.saturating_sub(self.last_frame_at_us);
        if !self.tracks.is_empty() && silent_us > CONTACT_TIMEOUT_US {
            // lift every contact (the pad stopped reporting them)
            let lifted = Frame {
                button: self.button_down,
                ..Frame::default()
            };
            self.frame(&lifted, now_us);
        }
        self.expire_tap_hold(now_us);
        self.coast(now_us);
    }

    /// Prefers the pad's scan time, which delayed reports do not distort.
    fn frame_dt_s(&mut self, frame: &Frame, now_us: u64) -> f32 {
        let host_dt_s = now_us.saturating_sub(self.last_frame_at_us) as f32 / US_PER_S;
        let dt_s = match (frame.scan_time_100us, self.last_scan_time_100us) {
            (Some(scan_time), Some(last)) if host_dt_s < MAX_FRAME_DT_S => {
                f32::from(scan_time.wrapping_sub(last)) * SCAN_TIME_UNIT_S
            }
            _ => host_dt_s,
        };
        self.last_scan_time_100us = frame.scan_time_100us;
        self.last_frame_at_us = now_us;
        dt_s.clamp(MIN_FRAME_DT_S, MAX_FRAME_DT_S)
    }

    fn finger_set_changed(&mut self, ids: &[u8], active: &[Track], now_us: u64) {
        if self.prev_active_ids.iter().any(|id| !ids.contains(id)) {
            self.lift_settle_until_us = now_us.saturating_add(LIFT_SETTLE_US);
        }
        self.carry_momentum(active.len(), now_us);
        if let [a, b] = *active {
            self.two_finger.start(a, b);
        }
        self.swipe.restart();
        self.two_finger.scroll_velocity_mm_per_s = Xy::default();
        self.pointer_speed_mm_per_s = 0.0;
    }

    fn apply_motion(&mut self, active: &[Track], dt_s: f32, now_us: u64) {
        let pair_mode = (active.len() == 2).then_some(self.two_finger.mode);
        let pointing = self.clicked_button != 0
            || active.len() == 1
            || pair_mode == Some(Mode::PointerWithRestingFinger);
        match *active {
            [] => {}
            _ if pointing && !self.gesture_fired => self.move_pointer(active, dt_s, now_us),
            [a, b] if !self.gesture_fired || pair_mode == Some(Mode::Pinch) => {
                self.move_pair(a, b, dt_s);
            }
            [_, _, _] | [_, _, _, _] => self.swipe(active),
            _ => {}
        }
    }

    fn base_buttons(&self) -> u8 {
        let tap_hold = if self.tap.holds_left() { LEFT } else { 0 };
        tap_hold | self.clicked_button
    }

    fn emit_base_buttons(&mut self) {
        self.out.set_buttons(self.base_buttons());
    }

    fn click(&mut self, button: u8) {
        self.swipe.desktop_shown = false;
        let held = self.base_buttons();
        self.out.set_buttons(held | button);
        self.out.set_buttons(held);
    }

    fn shortcut(&mut self, shortcut: Shortcut) {
        log::debug!("gesture: {shortcut:?}");
        if shortcut != Shortcut::ShowDesktop {
            self.swipe.desktop_shown = false;
        }
        self.out.shortcut(shortcut);
    }
}

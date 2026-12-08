//! Physical clicks.
//!
//! The button follows Windows, so two fingers or the lower right corner click right and three
//! fingers click middle. Only fingers near the clicking one count, as in libinput's
//! clickfinger.

use super::Engine;
use super::track::Track;
use super::xy::Xy;
use crate::buttons::{LEFT, MIDDLE, RIGHT};

const CLICKFINGER_SPREAD_MM: Xy = Xy { x: 40.0, y: 30.0 };
/// Starts the right-click zone at this fraction of the width.
const RIGHT_CLICK_ZONE_START: f32 = 0.5;
/// Gives the zone this fraction of the height (Windows RightClickZoneHeight: 25 %).
const RIGHT_CLICK_ZONE_HEIGHT: f32 = 0.25;
const CLICK_FREEZE_US: u64 = 60_000;

impl Engine {
    pub(super) fn physical_button_changed(&mut self, pressed: bool, active: &[Track], now_us: u64) {
        self.button_down = pressed;
        self.clicked_button = 0;
        if pressed {
            self.clicked_button = self.click_button(active, now_us);
            self.tap.spoil();
            self.swipe.desktop_shown = false;
        }
        self.emit_base_buttons();
        // hold the pointer still because pressing the pad shifts the finger
        self.click_freeze_until_us = now_us.saturating_add(CLICK_FREEZE_US);
    }

    fn click_button(&self, active: &[Track], now_us: u64) -> u8 {
        let Some(clicking) = clicking_finger(active, now_us) else {
            return LEFT;
        };
        let near = |track: &&Track| (track.at_mm - clicking.at_mm).within(CLICKFINGER_SPREAD_MM);
        match active.iter().filter(near).count() {
            3.. => MIDDLE,
            2 => RIGHT,
            _ if self.in_right_click_zone(clicking.at_mm) => RIGHT,
            _ => LEFT,
        }
    }

    fn in_right_click_zone(&self, at_mm: Xy) -> bool {
        let pad_mm = self.pad_mm;
        at_mm.x > pad_mm.x * RIGHT_CLICK_ZONE_START
            && at_mm.y > pad_mm.y - pad_mm.y * RIGHT_CLICK_ZONE_HEIGHT
    }
}

/// Picks the finger that landed last, preferring ones that do not rest.
fn clicking_finger(active: &[Track], now_us: u64) -> Option<Track> {
    let latest = |include_resting: bool| {
        let fingers = active.iter().copied();
        fingers
            .filter(|track| include_resting || !track.is_resting(now_us))
            .max_by_key(|track| track.landed_at_us)
    };
    latest(false).or_else(|| latest(true))
}

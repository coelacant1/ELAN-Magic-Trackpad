//! Three and four finger swipes.
//!
//! The shortcuts follow the Windows touchpad settings. Three fingers sideways open the app
//! switcher and step through it until they lift. Four fingers sideways switch desktops. A
//! swipe up opens Task View and a swipe down shows the desktop, with either number of fingers.

use libm::fabsf;

use super::Engine;
use super::outbox::SHORTCUT_QUEUE_LEN;
use super::track::Track;
use super::xy::Xy;
use crate::Shortcut;

const SWIPE_MM: f32 = 20.0;
const SWITCHER_STEP_MM: f32 = 18.0;
const SWITCHER_FINGERS: usize = 3;

#[derive(Default)]
pub(super) struct Swipe {
    travel_mm: Xy,
    /// Holds the travel at the last step while the switcher is open.
    switcher_reference_mm: Option<f32>,
    pub desktop_shown: bool,
}

impl Swipe {
    /// Starts measuring afresh, unless the open switcher still follows the travel.
    pub fn restart(&mut self) {
        if self.switcher_reference_mm.is_none() {
            self.travel_mm = Xy::default();
        }
    }
}

impl Engine {
    pub(super) fn swipe(&mut self, active: &[Track]) {
        let step_sum_mm = active
            .iter()
            .fold(Xy::default(), |sum, track| sum + track.step_mm);
        self.swipe.travel_mm += step_sum_mm / active.len() as f32;
        let travel_mm = self.swipe.travel_mm;
        if let Some(reference_mm) = self.swipe.switcher_reference_mm {
            self.step_switcher(travel_mm.x, reference_mm);
            return;
        }
        let (across_mm, along_mm) = (fabsf(travel_mm.x), fabsf(travel_mm.y));
        if self.gesture_fired || (across_mm < SWIPE_MM && along_mm < SWIPE_MM) {
            return;
        }
        self.gesture_fired = true;
        if across_mm < along_mm {
            self.swipe_vertically(travel_mm.y < 0.0);
        } else if active.len() == SWITCHER_FINGERS {
            self.shortcut(Shortcut::AppSwitcherOpen);
            self.swipe.switcher_reference_mm = Some(travel_mm.x);
        } else if travel_mm.x < 0.0 {
            self.shortcut(Shortcut::NextDesktop);
        } else {
            self.shortcut(Shortcut::PreviousDesktop);
        }
    }

    fn step_switcher(&mut self, travel_mm: f32, mut reference_mm: f32) {
        // stop at what the queue holds; later frames step the rest
        for _ in 0..SHORTCUT_QUEUE_LEN {
            if fabsf(travel_mm - reference_mm) < SWITCHER_STEP_MM {
                break;
            }
            if travel_mm > reference_mm {
                self.shortcut(Shortcut::AppSwitcherNext);
                reference_mm += SWITCHER_STEP_MM;
            } else {
                self.shortcut(Shortcut::AppSwitcherPrevious);
                reference_mm -= SWITCHER_STEP_MM;
            }
        }
        self.swipe.switcher_reference_mm = Some(reference_mm);
    }

    /// Restores the windows on a swipe up after Show Desktop, like Windows.
    fn swipe_vertically(&mut self, up: bool) {
        let shown = self.swipe.desktop_shown;
        match (up, shown) {
            (true, false) => self.shortcut(Shortcut::TaskView),
            (true, true) | (false, false) => {
                self.shortcut(Shortcut::ShowDesktop);
                self.swipe.desktop_shown = !shown;
            }
            (false, true) => {}
        }
    }

    pub(super) fn commit_switcher(&mut self) {
        if self.swipe.switcher_reference_mm.take().is_some() {
            self.shortcut(Shortcut::AppSwitcherCommit);
        }
    }
}

//! Two fingers: scroll, pinch, or point past a resting finger.
//!
//! The pair stays undecided until its motion since landing shows which it is. A scroll that
//! starts along one axis locks to it until the fingers travel diagonally.

use libm::fabsf;

use super::Engine;
use super::outbox::SHORTCUT_QUEUE_LEN;
use super::track::Track;
use super::xy::Xy;
use crate::Shortcut;

const PINCH_MIN_FINGER_TRAVEL_MM: f32 = 1.5;
const PINCH_START_MM: f32 = 4.0;
const PINCH_STEP_MM: f32 = 8.0;
const RESTING_FINGER_MAX_TRAVEL_MM: f32 = 1.0;
const POINTING_FINGER_MIN_TRAVEL_MM: f32 = 4.0;
const SCROLL_START_MM: f32 = 2.0;
/// Scrolls after this much travel even when the fingers also spread.
const SCROLL_FORCE_MM: f32 = 6.0;
const SCROLL_UNLOCK_TRAVEL_MM: f32 = 5.0;
const DOMINANT_MOTION_RATIO: f32 = 1.2;
const AXIS_LOCK_RATIO: f32 = 2.0;
const TAN_30_DEG: f32 = 0.577;
const SCROLL_VELOCITY_KEEP: f32 = 0.6;
const SCROLL_VELOCITY_GAIN: f32 = 0.4;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Undecided,
    Scroll,
    Pinch,
    PointerWithRestingFinger,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ScrollLock {
    #[default]
    Free,
    Vertical,
    Horizontal,
}

impl ScrollLock {
    fn from_travel(travel_mm: Xy) -> Self {
        let (across_mm, along_mm) = (fabsf(travel_mm.x), fabsf(travel_mm.y));
        if along_mm > AXIS_LOCK_RATIO * across_mm {
            ScrollLock::Vertical
        } else if across_mm > AXIS_LOCK_RATIO * along_mm {
            ScrollLock::Horizontal
        } else {
            ScrollLock::Free
        }
    }

    fn apply(self, motion: Xy) -> Xy {
        match self {
            ScrollLock::Free => motion,
            ScrollLock::Vertical => Xy { x: 0.0, ..motion },
            ScrollLock::Horizontal => Xy { y: 0.0, ..motion },
        }
    }
}

/// Describes how a finger pair has moved since it formed.
struct PairMotion {
    travel_mm: [f32; 2],
    start_spacing_mm: f32,
    spacing_mm: f32,
    centroid_travel_mm: Xy,
    centroid_step_mm: Xy,
}

impl PairMotion {
    fn classify(&self) -> Mode {
        let [a_mm, b_mm] = self.travel_mm;
        let (least_mm, most_mm) = (a_mm.min(b_mm), a_mm.max(b_mm));
        let spread_mm = fabsf(self.spacing_mm - self.start_spacing_mm);
        let centroid_mm = self.centroid_travel_mm.length();
        let pinching = least_mm >= PINCH_MIN_FINGER_TRAVEL_MM
            && spread_mm >= PINCH_START_MM
            && spread_mm > centroid_mm * DOMINANT_MOTION_RATIO;
        let one_rests = least_mm < RESTING_FINGER_MAX_TRAVEL_MM;
        let moving_together =
            centroid_mm >= SCROLL_START_MM && centroid_mm > spread_mm * DOMINANT_MOTION_RATIO;
        if pinching {
            Mode::Pinch
        } else if one_rests && most_mm >= POINTING_FINGER_MIN_TRAVEL_MM {
            Mode::PointerWithRestingFinger
        } else if moving_together || centroid_mm >= SCROLL_FORCE_MM {
            Mode::Scroll
        } else {
            Mode::Undecided
        }
    }
}

#[derive(Default)]
pub(super) struct TwoFinger {
    pub mode: Mode,
    at_start: [Track; 2],
    pinch_reference_mm: f32,
    scroll_lock: ScrollLock,
    unlock_travel_mm: Xy,
    pub scroll_velocity_mm_per_s: Xy,
}

impl TwoFinger {
    pub fn start(&mut self, a: Track, b: Track) {
        self.mode = Mode::Undecided;
        self.at_start = [a, b];
        self.scroll_lock = ScrollLock::Free;
        self.unlock_travel_mm = Xy::default();
    }

    fn motion(&self, mut a: Track, mut b: Track) -> PairMotion {
        let [a_start, b_start] = self.at_start;
        if a.id != a_start.id {
            core::mem::swap(&mut a, &mut b);
        }
        let a_travel_mm = a.at_mm - a_start.at_mm;
        let b_travel_mm = b.at_mm - b_start.at_mm;
        PairMotion {
            travel_mm: [a_travel_mm.length(), b_travel_mm.length()],
            start_spacing_mm: (a_start.at_mm - b_start.at_mm).length(),
            spacing_mm: (a.at_mm - b.at_mm).length(),
            centroid_travel_mm: (a_travel_mm + b_travel_mm) / 2.0,
            centroid_step_mm: (a.step_mm + b.step_mm) / 2.0,
        }
    }

    /// Frees a locked scroll after enough travel between 30 and 60 degrees.
    fn unlock_after_diagonal(&mut self, step_mm: Xy) {
        self.unlock_travel_mm += step_mm;
        if self.unlock_travel_mm.length() < SCROLL_UNLOCK_TRAVEL_MM {
            return;
        }
        let (across_mm, along_mm) = (
            fabsf(self.unlock_travel_mm.x),
            fabsf(self.unlock_travel_mm.y),
        );
        if across_mm.min(along_mm) >= TAN_30_DEG * across_mm.max(along_mm) {
            self.scroll_lock = ScrollLock::Free;
        }
        self.unlock_travel_mm = Xy::default();
    }
}

impl Engine {
    pub(super) fn move_pair(&mut self, a: Track, b: Track, dt_s: f32) {
        let pair = self.two_finger.motion(a, b);
        let mut scroll_mm = pair.centroid_step_mm;
        if self.two_finger.mode == Mode::Undecided {
            self.two_finger.mode = pair.classify();
            match self.two_finger.mode {
                Mode::Pinch => {
                    self.two_finger.pinch_reference_mm = pair.start_spacing_mm;
                    self.gesture_fired = true;
                }
                Mode::Scroll => {
                    self.two_finger.scroll_lock = ScrollLock::from_travel(pair.centroid_travel_mm);
                    // scroll the travel spent deciding too, because the velocity omits it
                    scroll_mm = pair.centroid_travel_mm;
                }
                Mode::Undecided | Mode::PointerWithRestingFinger => return,
            }
        }
        match self.two_finger.mode {
            Mode::Pinch => self.pinch_zoom(pair.spacing_mm),
            Mode::Scroll => self.scroll_pair(scroll_mm, pair.centroid_step_mm, dt_s),
            Mode::Undecided | Mode::PointerWithRestingFinger => {}
        }
    }

    fn pinch_zoom(&mut self, spacing_mm: f32) {
        // stop at what the queue holds; later frames zoom the rest
        for _ in 0..SHORTCUT_QUEUE_LEN {
            let widened_mm = spacing_mm - self.two_finger.pinch_reference_mm;
            let (shortcut, step_mm) = if widened_mm >= PINCH_STEP_MM {
                (Shortcut::ZoomIn, PINCH_STEP_MM)
            } else if widened_mm <= -PINCH_STEP_MM {
                (Shortcut::ZoomOut, -PINCH_STEP_MM)
            } else {
                break;
            };
            self.shortcut(shortcut);
            self.two_finger.pinch_reference_mm += step_mm;
        }
    }

    fn scroll_pair(&mut self, delta_mm: Xy, step_mm: Xy, dt_s: f32) {
        let pair = &mut self.two_finger;
        if pair.scroll_lock != ScrollLock::Free {
            pair.unlock_after_diagonal(step_mm);
        }
        let lock = pair.scroll_lock;
        let step_velocity = lock.apply(step_mm) * SCROLL_VELOCITY_GAIN / dt_s;
        pair.scroll_velocity_mm_per_s =
            pair.scroll_velocity_mm_per_s * SCROLL_VELOCITY_KEEP + step_velocity;
        self.scroll_by(lock.apply(delta_mm));
    }
}

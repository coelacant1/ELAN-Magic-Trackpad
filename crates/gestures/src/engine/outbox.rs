//! Reports waiting for the host to poll.

use heapless::Deque;

use super::xy::Xy;
use crate::{MouseReport, Output, Shortcut};

const BUTTON_QUEUE_LEN: usize = 8;
pub(super) const SHORTCUT_QUEUE_LEN: usize = 16;

#[derive(Default)]
pub(super) struct Outbox {
    /// Keeps the fraction of a count that no report has carried yet.
    pointer_counts: Xy,
    wheel_ticks: f32,
    pan_ticks: f32,
    button_states: Deque<u8, BUTTON_QUEUE_LEN>,
    sent_buttons: u8,
    shortcuts: Deque<Shortcut, SHORTCUT_QUEUE_LEN>,
}

impl Outbox {
    pub fn poll(&mut self) -> Option<Output> {
        if let Some(shortcut) = self.shortcuts.pop_front() {
            return Some(Output::Shortcut(shortcut));
        }
        let next_buttons = self.button_states.pop_front();
        if next_buttons.is_none() && !self.has_whole_count() {
            return None;
        }
        self.sent_buttons = next_buttons.unwrap_or(self.sent_buttons);
        Some(Output::Mouse(MouseReport {
            buttons: self.sent_buttons,
            dx: take_whole(&mut self.pointer_counts.x, i16::MAX),
            dy: take_whole(&mut self.pointer_counts.y, i16::MAX),
            wheel: take_whole(&mut self.wheel_ticks, i8::MAX.into()) as i8,
            pan: take_whole(&mut self.pan_ticks, i8::MAX.into()) as i8,
        }))
    }

    fn has_whole_count(&self) -> bool {
        let pending = [
            self.pointer_counts.x,
            self.pointer_counts.y,
            self.wheel_ticks,
            self.pan_ticks,
        ];
        pending.iter().any(|&amount| amount as i32 != 0)
    }

    pub fn move_pointer(&mut self, counts: Xy) {
        self.pointer_counts += counts;
    }

    pub fn scroll(&mut self, wheel_ticks: f32, pan_ticks: f32) {
        self.wheel_ticks += wheel_ticks;
        self.pan_ticks += pan_ticks;
    }

    pub fn set_buttons(&mut self, buttons: u8) {
        let queued = self.button_states.back().copied();
        if buttons != queued.unwrap_or(self.sent_buttons) {
            push_or_replace_newest(&mut self.button_states, buttons);
        }
    }

    pub fn shortcut(&mut self, shortcut: Shortcut) {
        push_or_replace_newest(&mut self.shortcuts, shortcut);
    }

    /// Drops queued motion and clicks, then reports every button released.
    pub fn release_buttons(&mut self) {
        let shortcuts = core::mem::take(&mut self.shortcuts);
        *self = Self {
            shortcuts,
            ..Self::default()
        };
        push_or_replace_newest(&mut self.button_states, 0);
    }
}

/// Overwrites a full queue's newest item because the final state matters.
fn push_or_replace_newest<T, const N: usize>(queue: &mut Deque<T, N>, item: T) {
    if let Err(item) = queue.push_back(item)
        && let Some(newest) = queue.back_mut()
    {
        *newest = item;
    }
}

fn take_whole(amount: &mut f32, limit: i16) -> i16 {
    let whole = (*amount as i16).clamp(-limit, limit);
    *amount -= f32::from(whole);
    whole
}

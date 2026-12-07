//! Keyboard shortcuts for the gesture engine's [`Shortcut`]s, per host.

use gestures::Shortcut;
use heapless::Vec;

pub mod code {
    pub const D: u8 = 0x07;
    pub const N: u8 = 0x11;
    pub const S: u8 = 0x16;
    pub const TAB: u8 = 0x2B;
    pub const SPACE: u8 = 0x2C;
    pub const MINUS: u8 = 0x2D;
    pub const EQUAL: u8 = 0x2E;
    pub const F11: u8 = 0x44;
    pub const RIGHT: u8 = 0x4F;
    pub const LEFT: u8 = 0x50;
    pub const UP: u8 = 0x52;
}

pub mod modifier {
    pub const CTRL: u8 = 0x01;
    pub const SHIFT: u8 = 0x02;
    pub const ALT: u8 = 0x04;
    /// Cmd on macOS, Windows key on Windows.
    pub const GUI: u8 = 0x08;
}

/// Fits the longest sequence: modifier down, key down, key up.
pub const MAX_REPORTS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Mac,
    Windows,
}

impl Profile {
    /// Returns the modifiers and key to tap, if the host has any.
    fn chord(self, shortcut: Shortcut) -> Option<(u8, u8)> {
        match self {
            Profile::Mac => mac_chord(shortcut),
            Profile::Windows => windows_chord(shortcut),
        }
    }

    fn switcher_modifier(self) -> u8 {
        match self {
            Profile::Mac => modifier::GUI,
            Profile::Windows => modifier::ALT,
        }
    }
}

fn mac_chord(shortcut: Shortcut) -> Option<(u8, u8)> {
    use code::*;
    use modifier::*;
    match shortcut {
        Shortcut::TaskView => Some((CTRL, UP)),
        Shortcut::ShowDesktop => Some((0, F11)),
        Shortcut::NextDesktop => Some((CTRL, RIGHT)),
        Shortcut::PreviousDesktop => Some((CTRL, LEFT)),
        Shortcut::AppSwitcherOpen | Shortcut::AppSwitcherNext => Some((0, TAB)),
        Shortcut::AppSwitcherPrevious => Some((SHIFT, TAB)),
        Shortcut::ZoomIn => Some((GUI, EQUAL)),
        Shortcut::ZoomOut => Some((GUI, MINUS)),
        Shortcut::Search => Some((GUI, SPACE)),
        Shortcut::Notifications | Shortcut::AppSwitcherCommit => None,
    }
}

fn windows_chord(shortcut: Shortcut) -> Option<(u8, u8)> {
    use code::*;
    use modifier::*;
    match shortcut {
        Shortcut::TaskView => Some((GUI, TAB)),
        Shortcut::ShowDesktop => Some((GUI, D)),
        Shortcut::NextDesktop => Some((CTRL | GUI, RIGHT)),
        Shortcut::PreviousDesktop => Some((CTRL | GUI, LEFT)),
        Shortcut::AppSwitcherOpen | Shortcut::AppSwitcherNext => Some((0, TAB)),
        Shortcut::AppSwitcherPrevious => Some((SHIFT, TAB)),
        Shortcut::ZoomIn => Some((CTRL, EQUAL)),
        Shortcut::ZoomOut => Some((CTRL, MINUS)),
        Shortcut::Search => Some((GUI, S)),
        Shortcut::Notifications => Some((GUI, N)),
        Shortcut::AppSwitcherCommit => None,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyState {
    pub modifiers: u8,
    pub key: u8,
}

/// Keeps the app switcher's modifier held across shortcuts.
#[derive(Debug)]
pub struct KeyMapper {
    pub profile: Profile,
    held: u8,
}

impl KeyMapper {
    pub fn new(profile: Profile) -> Self {
        Self { profile, held: 0 }
    }

    /// Returns the keyboard states to send in order for one shortcut.
    pub fn reports(&mut self, shortcut: Shortcut) -> Vec<KeyState, MAX_REPORTS> {
        let was_held = self.held;
        self.held = match shortcut {
            Shortcut::AppSwitcherOpen => self.profile.switcher_modifier(),
            Shortcut::AppSwitcherCommit => 0,
            _ => was_held,
        };
        let held = KeyState {
            modifiers: self.held,
            key: 0,
        };
        let hold_change = (self.held != was_held).then_some(held);
        let tap = self.profile.chord(shortcut).map(|(modifiers, key)| {
            [
                KeyState {
                    modifiers: self.held | modifiers,
                    key,
                },
                held,
            ]
        });
        hold_change
            .into_iter()
            .chain(tap.into_iter().flatten())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switcher_holds_modifier_until_commit() {
        let mut mapper = KeyMapper::new(Profile::Windows);
        let alt = |key| KeyState {
            modifiers: modifier::ALT,
            key,
        };
        let tab = [alt(code::TAB), alt(0)];
        assert_eq!(
            mapper.reports(Shortcut::AppSwitcherOpen),
            [alt(0), tab[0], tab[1]]
        );
        assert_eq!(mapper.reports(Shortcut::AppSwitcherNext), tab);
        assert_eq!(
            mapper.reports(Shortcut::AppSwitcherCommit),
            [KeyState::default()]
        );
    }

    #[test]
    fn notifications_is_win_n_on_windows_only() {
        let win_n = KeyState {
            modifiers: modifier::GUI,
            key: code::N,
        };
        let on_windows = KeyMapper::new(Profile::Windows).reports(Shortcut::Notifications);
        assert_eq!(on_windows, [win_n, KeyState::default()]);
        assert!(
            KeyMapper::new(Profile::Mac)
                .reports(Shortcut::Notifications)
                .is_empty()
        );
    }
}

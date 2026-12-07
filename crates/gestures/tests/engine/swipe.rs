use gestures::Shortcut;
use gestures::buttons::{LEFT, MIDDLE};

use super::{Sim, Touch, buttons, shortcuts};

const RESTING_THUMB: Touch = (9, 60.0, 85.0);

fn three_fingers_at(sim: &mut Sim, x: f32) {
    sim.frame(
        &[(0, x, 30.0), (1, x + 15.0, 30.0), (2, x + 30.0, 30.0)],
        false,
    );
}

fn three_finger_vertical(sim: &mut Sim, down: bool) {
    for i in 0..15 {
        let travel = i as f32 * 2.0;
        let y = if down { 20.0 + travel } else { 60.0 - travel };
        sim.frame(&[(0, 40.0, y), (1, 55.0, y), (2, 70.0, y)], false);
    }
    sim.frame(&[], false);
    sim.idle(50);
}

#[test]
fn three_finger_swipe_opens_and_commits_switcher() {
    let mut sim = Sim::new();
    for i in 0..30 {
        three_fingers_at(&mut sim, 40.0 + i as f32 * 2.0);
    }
    sim.frame(&[], false);
    let sent = shortcuts(&sim.drain());
    assert_eq!(sent.first(), Some(&Shortcut::AppSwitcherOpen));
    assert_eq!(sent.last(), Some(&Shortcut::AppSwitcherCommit));
    assert!(sent.contains(&Shortcut::AppSwitcherNext));
}

#[test]
fn switcher_steps_keep_remainder() {
    let mut sim = Sim::new();
    for i in 0..12 {
        three_fingers_at(&mut sim, 10.0 + i as f32 * 7.0);
    }
    let sent = shortcuts(&sim.drain());
    let is_next = |shortcut: &&Shortcut| **shortcut == Shortcut::AppSwitcherNext;
    assert_eq!(sent.iter().filter(is_next).count(), 3, "{sent:?}");
}

#[test]
fn unpolled_switcher_still_commits() {
    let mut sim = Sim::new();
    for i in (0..60).chain((0..60).rev()).chain(0..60) {
        three_fingers_at(&mut sim, 10.0 + i as f32 * 2.0);
    }
    sim.frame(&[], false);
    let sent = shortcuts(&sim.drain());
    assert_eq!(sent.len(), 16, "the queue was not filled: {sent:?}");
    assert_eq!(sent.last(), Some(&Shortcut::AppSwitcherCommit));
}

#[test]
fn four_finger_swipe_left_goes_to_next_desktop() {
    let mut sim = Sim::new();
    for i in 0..20 {
        let x = 100.0 - i as f32 * 2.0;
        let fingers = [
            (0, x, 30.0),
            (1, x + 10.0, 30.0),
            (2, x + 20.0, 30.0),
            (3, x + 30.0, 30.0),
        ];
        sim.frame(&fingers, false);
    }
    assert_eq!(shortcuts(&sim.drain()), [Shortcut::NextDesktop]);
}

#[test]
fn swipe_up_after_show_desktop_restores() {
    let mut sim = Sim::new();
    three_finger_vertical(&mut sim, false);
    three_finger_vertical(&mut sim, true);
    three_finger_vertical(&mut sim, false);
    three_finger_vertical(&mut sim, false);
    let expected = [
        Shortcut::TaskView,
        Shortcut::ShowDesktop,
        Shortcut::ShowDesktop,
        Shortcut::TaskView,
    ];
    assert_eq!(shortcuts(&sim.drain()), expected);
}

#[test]
fn tap_and_switcher_work_after_swipe_with_resting_thumb() {
    let mut sim = Sim::new();
    sim.frames(40, &[RESTING_THUMB]);
    for i in 0..15 {
        let x = 30.0 + i as f32 * 2.0;
        let fingers = [
            RESTING_THUMB,
            (0, x, 30.0),
            (1, x + 15.0, 30.0),
            (2, x + 30.0, 30.0),
        ];
        sim.frame(&fingers, false);
    }
    sim.frame(&[RESTING_THUMB], false);
    let sent = shortcuts(&sim.drain());
    assert_eq!(sent.first(), Some(&Shortcut::AppSwitcherOpen));
    assert_eq!(
        sent.last(),
        Some(&Shortcut::AppSwitcherCommit),
        "switcher commits while the thumb rests"
    );
    sim.frames(30, &[RESTING_THUMB]);
    sim.frames(2, &[RESTING_THUMB, (3, 70.0, 40.0)]);
    sim.frames(40, &[RESTING_THUMB]);
    assert_eq!(buttons(&sim.drain()), [LEFT, 0]);
}

#[test]
fn reset_releases_buttons_and_app_switcher() {
    let mut sim = Sim::new();
    for i in 0..15 {
        three_fingers_at(&mut sim, 30.0 + i as f32 * 2.0);
    }
    sim.frame(&[(0, 58.0, 30.0), (1, 73.0, 30.0), (2, 88.0, 30.0)], true);
    assert_eq!(buttons(&sim.drain()), [MIDDLE]);
    sim.engine.reset();
    let outputs = sim.drain();
    assert_eq!(shortcuts(&outputs), [Shortcut::AppSwitcherCommit]);
    assert_eq!(buttons(&outputs), [0]);
}

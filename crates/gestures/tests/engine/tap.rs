use gestures::Shortcut;
use gestures::buttons::{LEFT, RIGHT};

use super::{Sim, Touch, buttons, dx, mouse, shortcuts};

const THUMB: Touch = (9, 60.0, 85.0);

#[test]
fn tap_works_with_resting_thumb() {
    let mut sim = Sim::new();
    sim.frames(40, &[THUMB]);
    sim.drain();
    sim.frames(2, &[THUMB, (1, 70.0, 40.0)]);
    sim.frames(41, &[THUMB]);
    assert_eq!(buttons(&sim.drain()), [LEFT, 0]);
}

#[test]
fn tap_works_with_resting_finger() {
    let mut sim = Sim::new();
    sim.frames(40, &[(0, 30.0, 40.0)]);
    sim.drain();
    sim.frames(2, &[(0, 30.0, 40.0), (1, 90.0, 40.0)]);
    sim.frames(41, &[(0, 30.0, 40.0)]);
    assert_eq!(buttons(&sim.drain()), [LEFT, 0]);
}

#[test]
fn two_finger_tap_with_resting_thumb_clicks_right() {
    let mut sim = Sim::new();
    sim.frames(40, &[THUMB]);
    sim.drain();
    sim.frames(2, &[THUMB, (1, 60.0, 40.0), (2, 80.0, 40.0)]);
    sim.frame(&[THUMB], false);
    assert_eq!(buttons(&sim.drain()), [RIGHT, 0]);
}

#[test]
fn thumb_landing_with_finger_counts_as_finger() {
    let mut sim = Sim::new();
    sim.frames(2, &[(0, 60.0, 84.0), (1, 75.0, 70.0)]);
    sim.frame(&[], false);
    assert_eq!(buttons(&sim.drain()), [RIGHT, 0]);
}

#[test]
fn tap_timer_restarts_on_each_finger_down() {
    let mut sim = Sim::new();
    // land the second finger 120 ms in, lift both 100 ms later
    sim.frames(15, &[(0, 50.0, 40.0)]);
    sim.frames(12, &[(0, 50.0, 40.0), (1, 70.0, 40.0)]);
    sim.frame(&[], false);
    assert_eq!(buttons(&sim.drain()), [RIGHT, 0]);
}

#[test]
fn tap_rejects_two_mm_of_motion() {
    let mut sim = Sim::new();
    sim.frame(&[(0, 50.0, 40.0)], false);
    sim.frame(&[(0, 51.8, 40.0)], false);
    sim.frame(&[], false);
    sim.idle(300);
    assert!(buttons(&sim.drain()).iter().all(|&held| held == 0));
}

#[test]
fn edge_contact_does_not_tap() {
    let mut sim = Sim::new();
    sim.frames(2, &[(0, 3.0, 40.0)]);
    sim.frame(&[], false);
    sim.idle(300);
    assert_eq!(sim.drain(), []);
}

#[test]
fn three_and_four_finger_taps_send_shortcuts() {
    let mut sim = Sim::new();
    let touches = [
        (0, 40.0, 40.0),
        (1, 55.0, 38.0),
        (2, 70.0, 37.0),
        (3, 85.0, 40.0),
    ];
    sim.frames(3, &touches[..3]);
    sim.frame(&[], false);
    sim.idle(300);
    sim.frames(3, &touches);
    sim.frame(&[], false);
    assert_eq!(
        shortcuts(&sim.drain()),
        [Shortcut::Search, Shortcut::Notifications]
    );
}

#[test]
fn double_tap_double_clicks() {
    let mut sim = Sim::new();
    sim.frames(2, &[(0, 50.0, 40.0)]);
    sim.frame(&[], false);
    sim.idle(60);
    sim.frames(2, &[(0, 50.0, 40.0)]);
    sim.frame(&[], false);
    sim.idle(300);
    assert_eq!(buttons(&sim.drain()), [LEFT, 0, LEFT, 0]);
}

#[test]
fn tap_drag_holds_left_while_moving() {
    let mut sim = Sim::new();
    sim.frames(2, &[(0, 50.0, 40.0)]);
    sim.frame(&[], false);
    sim.idle(60);
    for i in 0..30 {
        sim.frame(&[(0, 50.0 + i as f32, 40.0)], false);
    }
    let outputs = sim.drain();
    assert!(mouse(&outputs).all(|report| report.buttons == LEFT));
    assert!(dx(&outputs) > 50);
    sim.frame(&[], false);
    sim.idle(300);
    assert_eq!(buttons(&sim.drain()).last(), Some(&0));
}

#[test]
fn finger_turning_palm_does_not_tap() {
    let mut sim = Sim::new();
    sim.frame(&[(0, 50.0, 40.0)], false);
    sim.frame_with_palms(&[], &[(0, 50.0, 40.0)], false);
    sim.frame_with_palms(&[], &[(0, 50.0, 40.0)], false);
    sim.frame(&[], false);
    sim.idle(300);
    assert_eq!(sim.drain(), []);
}

#[test]
fn palm_lifting_during_finger_does_not_tap() {
    let mut sim = Sim::new();
    sim.frames(40, &[(0, 30.0, 40.0)]);
    sim.frame_with_palms(&[(0, 30.0, 40.0)], &[(1, 100.0, 60.0)], false);
    sim.frame_with_palms(&[(0, 30.0, 40.0)], &[(1, 100.0, 60.0)], false);
    sim.frames(40, &[(0, 30.0, 40.0)]);
    assert_eq!(sim.drain(), []);
}

#[test]
fn palm_landing_during_tap_cancels_it() {
    let mut sim = Sim::new();
    sim.frame(&[(0, 50.0, 40.0)], false);
    sim.frame_with_palms(&[(0, 50.0, 40.0)], &[(1, 120.0, 60.0)], false);
    sim.frame_with_palms(&[], &[(1, 120.0, 60.0)], false);
    sim.frame(&[], false);
    sim.idle(300);
    assert_eq!(sim.drain(), []);
}

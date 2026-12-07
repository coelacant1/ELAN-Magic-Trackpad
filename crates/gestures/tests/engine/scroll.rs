use gestures::{Config, Shortcut};

use super::{Sim, dx, pan, shortcuts, wheel};

fn fast_scroll(sim: &mut Sim) {
    for i in 0..15 {
        let y = 20.0 + i as f32 * 2.0;
        sim.frame(&[(0, 50.0, y), (1, 70.0, y)], false);
    }
}

#[test]
fn inverted_scroll_turns_wheel_and_pan_around() {
    let mut sim = Sim::new();
    sim.engine.set_config(Config {
        scroll_invert_x: true,
        scroll_invert_y: true,
        ..Config::default()
    });
    for i in 0..30 {
        let y = 20.0 + i as f32;
        sim.frame(&[(0, 50.0, y), (1, 70.0, y)], false);
    }
    sim.frame(&[], false);
    let turned = wheel(&sim.drain());
    assert!(turned > 3, "fingers down -> positive wheel, got {turned}");
    sim.idle(2000);
    sim.drain();
    for i in 0..30 {
        let x = 30.0 + i as f32;
        sim.frame(&[(2, x, 40.0), (3, x, 60.0)], false);
    }
    let panned = pan(&sim.drain());
    assert!(panned < -3, "fingers right -> negative pan, got {panned}");
}

#[test]
fn pinch_out_zooms_in() {
    let mut sim = Sim::new();
    for i in 0..30 {
        let spread = i as f32 * 0.6;
        sim.frame(&[(0, 50.0 - spread, 40.0), (1, 70.0 + spread, 40.0)], false);
    }
    let sent = shortcuts(&sim.drain());
    assert!(sent.len() >= 3, "{sent:?}");
    assert!(sent.iter().all(|&shortcut| shortcut == Shortcut::ZoomIn));
}

#[test]
fn one_finger_still_other_moving_is_not_a_pinch() {
    let mut sim = Sim::new();
    for i in 0..30 {
        sim.frame(&[(0, 50.0, 40.0), (1, 70.0 + i as f32, 40.0)], false);
    }
    let outputs = sim.drain();
    assert_eq!(shortcuts(&outputs), []);
    assert!(dx(&outputs) > 50, "the moving finger drives the pointer");
}

#[test]
fn finger_swap_with_constant_count_resets_baseline() {
    let mut sim = Sim::new();
    sim.frames(3, &[(0, 50.0, 40.0), (1, 70.0, 40.0)]);
    sim.frames(3, &[(0, 50.0, 40.0), (2, 100.0, 40.0)]);
    for i in 0..20 {
        let y = 40.0 + i as f32;
        sim.frame(&[(0, 50.0, y), (2, 100.0, y)], false);
    }
    let outputs = sim.drain();
    assert_eq!(shortcuts(&outputs), []);
    assert!(wheel(&outputs) < -3, "wheel={}", wheel(&outputs));
}

#[test]
fn scroll_axis_locks_at_start() {
    let mut sim = Sim::new();
    let (mut x, mut y) = (50.0, 20.0);
    for i in 0..40 {
        if i >= 6 && i % 2 == 0 {
            x += 0.6;
            y += 0.6;
        } else {
            y += 1.0;
        }
        sim.frame(&[(0, x, y), (1, x + 20.0, y)], false);
    }
    let outputs = sim.drain();
    assert!(wheel(&outputs) < -3);
    assert_eq!(pan(&outputs), 0);
}

#[test]
fn scroll_axis_unlocks_after_diagonal_motion() {
    let mut sim = Sim::new();
    let (mut x, mut y) = (40.0, 20.0);
    for i in 0..40 {
        if i < 6 {
            y += 1.0;
        } else {
            x += 0.8;
            y += 0.8;
        }
        sim.frame(&[(0, x, y), (1, x + 20.0, y)], false);
    }
    assert!(pan(&sim.drain()) > 2);
}

#[test]
fn momentum_coasts_after_lift() {
    let mut sim = Sim::new();
    fast_scroll(&mut sim);
    sim.frame(&[], false);
    sim.drain();
    sim.idle(200);
    assert!(wheel(&sim.drain()) < 0);
}

#[test]
fn momentum_waits_for_all_fingers_to_lift() {
    let mut sim = Sim::new();
    fast_scroll(&mut sim);
    sim.frame(&[(0, 50.0, 48.0)], false);
    sim.drain();
    sim.frames(40, &[(0, 50.0, 48.0)]);
    assert_eq!(wheel(&sim.drain()), 0);
}

#[test]
fn momentum_after_staggered_lift() {
    let mut sim = Sim::new();
    fast_scroll(&mut sim);
    sim.frame(&[(0, 50.0, 48.0)], false);
    sim.frame(&[], false);
    sim.drain();
    sim.idle(200);
    assert!(wheel(&sim.drain()) < 0);
}

#[test]
fn momentum_stops_on_touch() {
    let mut sim = Sim::new();
    fast_scroll(&mut sim);
    sim.frame(&[], false);
    sim.idle(20);
    sim.frame(&[(5, 60.0, 40.0)], false);
    sim.drain();
    sim.frames(30, &[(5, 60.0, 40.0)]);
    assert_eq!(wheel(&sim.drain()), 0);
}

#[test]
fn slow_scroll_decision_does_not_start_momentum() {
    let mut sim = Sim::new();
    for i in 0..8 {
        let y = 20.0 + i as f32 * 0.3;
        sim.frame(&[(0, 50.0, y), (1, 70.0, y)], false);
    }
    sim.frame(&[], false);
    sim.drain();
    sim.idle(200);
    assert_eq!(wheel(&sim.drain()), 0);
}

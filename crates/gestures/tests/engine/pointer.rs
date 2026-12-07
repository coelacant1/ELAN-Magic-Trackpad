use gestures::buttons::{LEFT, RIGHT};
use gestures::{Config, Engine};

use super::{HEIGHT_MM, START_US, Sim, WIDTH_MM};
use super::{buttons, dx, frame_of, mouse, total};

/// Drags a finger right, one frame per timestamp, and returns the travel.
fn pointer_dx(timestamps_us: &[u64], with_scan_time: bool) -> i32 {
    let mut engine = Engine::new(Config::default(), WIDTH_MM, HEIGHT_MM);
    let mut outputs = Vec::new();
    for (i, &now_us) in timestamps_us.iter().enumerate() {
        let mut frame = frame_of(&[(0, 30.0 + i as f32 * 0.8, 40.0)], &[], false);
        // pass through the 16-bit wrap
        let scan_time = (i as u16).wrapping_mul(80).wrapping_add(65000);
        frame.scan_time_100us = with_scan_time.then_some(scan_time);
        engine.frame(&frame, now_us);
        outputs.extend(std::iter::from_fn(|| engine.poll()));
    }
    dx(&outputs)
}

#[test]
fn velocity_uses_scan_time() {
    let even: Vec<u64> = (0..40).map(|i| START_US + i * 8_000).collect();
    // deliver reports in bursts: 1 ms, 15 ms, 1 ms, 15 ms
    let bursty = (0..40).map(|i| START_US + (i / 2) * 16_000 + (i % 2) * 1_000);
    let reference = pointer_dx(&even, false);
    let scanned = pointer_dx(&bursty.collect::<Vec<_>>(), true);
    assert!(
        (scanned - reference).abs() * 50 <= reference,
        "scan {scanned} vs reference {reference}"
    );
}

#[test]
fn slow_motion_is_decelerated() {
    let mut sim = Sim::new();
    for i in 0..100 {
        // 2.5 mm/s
        sim.frame(&[(0, 30.0 + i as f32 * 0.02, 40.0)], false);
    }
    let moved = dx(&sim.drain());
    // 2 mm at 8 counts/mm is 16 counts without deceleration
    assert!(moved <= 10, "dx={moved}");
}

#[test]
fn pointer_jump_is_discarded() {
    let mut sim = Sim::new();
    sim.frames(3, &[(0, 30.0, 40.0)]);
    sim.frame(&[(0, 90.0, 40.0)], false);
    assert_eq!(dx(&sim.drain()), 0);
}

#[test]
fn edge_contact_does_not_move_pointer_until_it_travels() {
    let mut sim = Sim::new();
    for i in 0..4 {
        sim.frame(&[(0, 3.0, 40.0 + i as f32)], false);
    }
    assert!(mouse(&sim.drain()).all(|report| report.dy == 0));
    for i in 4..20 {
        sim.frame(&[(0, 3.0, 40.0 + i as f32)], false);
    }
    assert!(total(&sim.drain(), |report| report.dy.into()) > 20);
}

#[test]
fn palm_never_moves_pointer_even_if_confident_again() {
    let mut sim = Sim::new();
    sim.frame_with_palms(&[], &[(0, 50.0, 40.0)], false);
    for i in 0..20 {
        let touch = [(0, 50.0 + i as f32, 40.0)];
        match i % 2 {
            0 => sim.frame(&touch, false),
            _ => sim.frame_with_palms(&[], &touch, false),
        }
    }
    assert_eq!(dx(&sim.drain()), 0);
}

#[test]
fn late_tick_does_not_lift_contacts() {
    let mut sim = Sim::new();
    sim.frames(2, &[(0, 50.0, 40.0)]);
    sim.engine.tick(sim.now_us - 1);
    assert_eq!(sim.drain(), [], "a lift here would count as a tap");
}

#[test]
fn right_click_zone_is_quarter_height() {
    let mut sim = Sim::new();
    sim.frame(&[(0, 120.0, 70.0)], false);
    sim.frame(&[(0, 120.0, 70.0)], true);
    sim.frame(&[(0, 120.0, 70.0)], false);
    assert_eq!(buttons(&sim.drain()), [RIGHT, 0]);
}

#[test]
fn resting_finger_in_corner_does_not_make_right_click() {
    let mut sim = Sim::new();
    let touches = [(0, 140.0, 72.0), (1, 60.0, 40.0)];
    sim.frames(60, &touches[..1]);
    sim.frames(3, &touches);
    sim.frame(&touches, true);
    sim.frame(&touches, false);
    assert_eq!(buttons(&sim.drain()), [LEFT, 0]);
}

#[test]
fn two_finger_click_is_right_click() {
    let mut sim = Sim::new();
    let touches = [(0, 50.0, 40.0), (1, 70.0, 40.0)];
    sim.frames(3, &touches);
    sim.frame(&touches, true);
    sim.frame(&touches, false);
    assert_eq!(buttons(&sim.drain()), [RIGHT, 0]);
}

#[test]
fn unpolled_clicks_end_on_the_held_button() {
    let mut sim = Sim::new();
    let touch = [(0, 50.0, 40.0)];
    for _ in 0..5 {
        sim.frame(&touch, false);
        sim.frame(&touch, true);
    }
    assert_eq!(buttons(&sim.drain()).last(), Some(&LEFT));
}

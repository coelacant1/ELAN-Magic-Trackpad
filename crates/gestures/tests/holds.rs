use gestures::CornerHold;
use touch::{Contact, Frame};

const CORNERS: [(f32, f32); 4] = [(10.0, 10.0), (140.0, 10.0), (10.0, 80.0), (140.0, 80.0)];

fn frame(points: &[(f32, f32)]) -> Frame {
    let contact = |(id, &(x_mm, y_mm))| Contact {
        id: id as u8,
        x_mm,
        y_mm,
        confident: id % 2 == 0,
        ..Contact::default()
    };
    Frame {
        contacts: points.iter().enumerate().map(contact).collect(),
        ..Frame::default()
    }
}

#[test]
fn corner_hold_fires_once_after_five_unbroken_seconds() {
    let mut hold = CornerHold::new(150.0, 90.0);
    let corners = frame(&CORNERS);
    assert!(!hold.update(&corners, 0));
    assert!(!hold.update(&frame(&CORNERS[..3]), 3_000_000));
    assert!(!hold.update(&corners, 4_000_000));
    assert!(!hold.update(&corners, 8_999_999));
    assert!(hold.update(&corners, 9_000_000));
    assert!(!hold.update(&corners, 10_000_000));
}

#[test]
fn corner_hold_needs_every_corner() {
    let mut hold = CornerHold::new(150.0, 90.0);
    let two_in_one_corner = frame(&[(10.0, 10.0), (12.0, 12.0), (10.0, 80.0), (140.0, 80.0)]);
    assert!(!hold.update(&two_in_one_corner, 0));
    assert!(!hold.update(&two_in_one_corner, 10_000_000));
    let one_in_center = frame(&[(10.0, 10.0), (75.0, 45.0), (10.0, 80.0), (140.0, 80.0)]);
    assert!(!hold.update(&one_in_center, 20_000_000));
}

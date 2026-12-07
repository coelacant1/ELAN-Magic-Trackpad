use fixtures::{ELAN_VENDOR_ID, elan_report_descriptor};
use touch::synthetic::Gesture;
use touch::{Extras, Frame, FrameAssembler, MAX_FINGERS};

const ELAN_FINGERS: usize = 5;

fn assemble(gesture: &Gesture) -> (Vec<Frame>, FrameAssembler) {
    let layout = hid_descriptor::parse(&elan_report_descriptor()).unwrap();
    let extras = Extras::detect(&layout, ELAN_VENDOR_ID);
    let mut assembler = FrameAssembler::new(layout.clone(), extras, 100.0).unwrap();
    let mut frames = Vec::new();
    for n in 0..gesture.frame_count() {
        gesture.frame(&layout, &extras, n, |report| {
            frames.extend(assembler.push(report))
        });
    }
    (frames, assembler)
}

fn first_x_mm(frame: &Frame) -> f32 {
    frame.contacts[0].x_mm
}

#[test]
fn every_finger_count_round_trips() {
    for fingers in 1..=ELAN_FINGERS {
        let gesture = Gesture::parse(&format!("{fingers} swipe 80"), ELAN_FINGERS).unwrap();
        let (frames, _) = assemble(&gesture);
        assert_eq!(frames.len(), usize::from(gesture.frame_count()));
        let (lift, touching) = frames.split_last().unwrap();
        assert!(lift.contacts.is_empty());
        for frame in touching {
            assert_eq!(frame.contacts.len(), fingers);
            assert!(frame.contacts.iter().all(|c| c.pressure.is_none()));
        }
    }
}

#[test]
fn swipe_moves_right_and_hold_stays() {
    let (swipe, _) = assemble(&Gesture::parse("2 swipe 400", ELAN_FINGERS).unwrap());
    let last_touching = swipe.len() - 2;
    assert!(first_x_mm(&swipe[last_touching]) - first_x_mm(&swipe[0]) > 30.0);
    let (hold, _) = assemble(&Gesture::parse("2 hold 400", ELAN_FINGERS).unwrap());
    assert_eq!(first_x_mm(&hold[0]), first_x_mm(&hold[last_touching]));
}

#[test]
fn ten_finger_swipe_stays_on_the_pad() {
    let gesture = Gesture::parse("10 swipe 80", MAX_FINGERS).unwrap();
    let (frames, assembler) = assemble(&gesture);
    let width_mm = assembler.geometry().width_mm;
    let contacts = frames.iter().flat_map(|frame| &frame.contacts);
    assert!(contacts.clone().count() > 0);
    assert!(contacts.clone().all(|contact| contact.x_mm <= width_mm));
}

#[test]
fn parse_limits() {
    let parsed = |args| Gesture::parse(args, ELAN_FINGERS).map(|gesture| gesture.to_string());
    assert_eq!(parsed("0"), None);
    assert_eq!(parsed("6"), None);
    assert_eq!(parsed("3 wiggle"), None);
    assert_eq!(parsed("3 hold 1x"), None);
    assert_eq!(parsed("3").unwrap(), "3 finger(s), Swipe, 100 frames");
    assert_eq!(parsed("3 hold 1").unwrap(), "3 finger(s), Hold, 1 frames");
    assert_eq!(
        parsed("3 hold 99999").unwrap(),
        "3 finger(s), Hold, 1250 frames"
    );
}

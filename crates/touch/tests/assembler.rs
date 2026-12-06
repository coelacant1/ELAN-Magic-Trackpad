use fixtures::{ELAN_VENDOR_ID, elan_report_descriptor};
use hid_descriptor::{PtpLayout, ReportKind};
use touch::{Contact, Extras, Frame, FrameAssembler, PalmGuard};

const TOUCH_REPORT_ID: u8 = 4;

fn elan() -> (PtpLayout, FrameAssembler) {
    let layout = hid_descriptor::parse(&elan_report_descriptor()).unwrap();
    let extras = Extras::detect(&layout, ELAN_VENDOR_ID);
    let assembler = FrameAssembler::new(layout.clone(), extras, 100.0).unwrap();
    (layout, assembler)
}

struct Touch {
    id: u8,
    x: i32,
    tip: bool,
    count: i32,
    button: bool,
    scan_time: u16,
}

const FIRST: Touch = Touch {
    id: 0,
    x: 100,
    tip: true,
    count: 1,
    button: false,
    scan_time: 0,
};

fn report(layout: &PtpLayout, touch: Touch) -> Vec<u8> {
    let mut data = vec![0u8; layout.report_len(ReportKind::Input, TOUCH_REPORT_ID)];
    let finger = layout.fingers[0];
    finger.tip.unwrap().set(&mut data, touch.tip.into());
    finger.confidence.unwrap().set(&mut data, 1);
    finger.contact_id.unwrap().set(&mut data, touch.id.into());
    finger.x.unwrap().set(&mut data, touch.x);
    finger.y.unwrap().set(&mut data, 100);
    layout.contact_count.unwrap().set(&mut data, touch.count);
    layout.buttons[0]
        .unwrap()
        .set(&mut data, touch.button.into());
    layout
        .scan_time
        .unwrap()
        .set(&mut data, touch.scan_time.into());
    [vec![TOUCH_REPORT_ID], data].concat()
}

fn ids(frame: &Frame) -> Vec<u8> {
    frame.contacts.iter().map(|contact| contact.id).collect()
}

#[test]
fn elan_trailer_pressure_and_size() {
    let (layout, mut assembler) = elan();
    let extras = Extras::detect(&layout, ELAN_VENDOR_ID);
    assert_eq!(extras.pressure.map(|field| field.bit_offset), Some(72));
    assert_eq!(extras.size.map(|field| field.bit_offset), Some(80));
    assert_eq!(Extras::detect(&layout, 0x1234), Extras::default());

    let captured = [
        0x04, 0x03, 0x6a, 0x07, 0x60, 0x08, 0xa6, 0xf3, 0x01, 0x80, 0x2a, 0x78,
    ];
    let frame = assembler.push(&captured).unwrap();
    assert_eq!(frame.contacts[0].pressure, Some(0x2a));
    assert_eq!(frame.contacts[0].size, Some((8, 7)));

    let first = [
        0x04, 0x03, 0x4d, 0x0b, 0x26, 0x03, 0x4e, 0xe6, 0x02, 0x80, 0x26, 0x77,
    ];
    let size_not_measured = [
        0x04, 0x13, 0xef, 0x05, 0x9c, 0x0a, 0x4e, 0xe6, 0x00, 0x80, 0x15, 0xff,
    ];
    assert!(assembler.push(&first).is_none());
    let frame = assembler.push(&size_not_measured).unwrap();
    assert_eq!(frame.contacts[0].size, Some((7, 7)));
    assert_eq!(
        (frame.contacts[1].size, frame.contacts[1].pressure),
        (None, None)
    );
}

#[test]
fn palm_guard_only_affects_contacts_that_start_during_a_palm() {
    let mut guard = PalmGuard::default();
    let mut confident = |ids: &[u8], palm: bool| {
        let contact = |&id| Contact {
            id,
            confident: true,
            ..Contact::default()
        };
        let mut frame = Frame {
            contacts: ids.iter().map(contact).collect(),
            ..Frame::default()
        };
        guard.apply(&mut frame, palm);
        frame
            .contacts
            .iter()
            .map(|contact| contact.confident)
            .collect::<Vec<_>>()
    };
    assert_eq!(confident(&[0], false), [true]); // pointing finger
    assert_eq!(confident(&[0, 1], true), [true, false]); // palm lands with contact 1
    assert_eq!(confident(&[0, 1], false), [true, false]); // guarded until it lifts
    assert_eq!(confident(&[0], false), [true]);
    assert_eq!(confident(&[0, 1], false), [true, true]); // a later touch is fine
}

#[test]
fn single_contact() {
    let (layout, mut assembler) = elan();
    let right_edge = Touch {
        x: 4654,
        button: true,
        ..FIRST
    };
    let frame = assembler.push(&report(&layout, right_edge)).unwrap();
    assert_eq!(frame.contacts.len(), 1);
    assert!((frame.contacts[0].x_mm - 149.6).abs() < 0.2);
    assert!(frame.button);
}

#[test]
fn hybrid_two_contacts() {
    let (layout, mut assembler) = elan();
    let first = report(&layout, Touch { count: 2, ..FIRST });
    let second = report(
        &layout,
        Touch {
            id: 1,
            x: 2000,
            count: 0,
            ..FIRST
        },
    );
    assert!(
        assembler.push(&first).is_none(),
        "frame incomplete after first contact"
    );
    assert_eq!(ids(&assembler.push(&second).unwrap()), [0, 1]);
}

#[test]
fn scan_time_change_starts_new_frame() {
    let (layout, mut assembler) = elan();
    let first = |scan_time| {
        report(
            &layout,
            Touch {
                count: 2,
                scan_time,
                ..FIRST
            },
        )
    };
    let second = |scan_time| {
        report(
            &layout,
            Touch {
                id: 1,
                count: 0,
                scan_time,
                ..FIRST
            },
        )
    };
    assert!(assembler.push(&first(10)).is_none());
    let after_lost_report = assembler.push(&second(90)).unwrap();
    assert_eq!(ids(&after_lost_report), [1]);
    assert_eq!(after_lost_report.scan_time_100us, Some(90));

    assert!(assembler.push(&first(170)).is_none());
    assert_eq!(ids(&assembler.push(&second(170)).unwrap()), [0, 1]);
}

#[test]
fn lift_reports_empty_frame() {
    let (layout, mut assembler) = elan();
    let lifted = report(
        &layout,
        Touch {
            tip: false,
            ..FIRST
        },
    );
    assert!(assembler.push(&lifted).unwrap().contacts.is_empty());
}

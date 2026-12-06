use hid_descriptor::{Error, Field, ReportKind, parse};

fn elan() -> Vec<u8> {
    let hex = include_str!("fixtures/elan_report_descriptor.hex");
    let digits: Vec<u8> = hex.bytes().filter(u8::is_ascii_hexdigit).collect();
    let byte = |pair: &[u8]| u8::from_str_radix(str::from_utf8(pair).unwrap(), 16).unwrap();
    digits.chunks(2).map(byte).collect()
}

#[test]
fn elan_layout() {
    let layout = parse(&elan()).unwrap();
    assert!(layout.is_touchpad());
    assert!(layout.uses_report_ids);
    assert_eq!(layout.touch_report_id, Some(4));
    assert_eq!(
        layout.fingers.len(),
        1,
        "hybrid reporting: one finger per report"
    );

    let finger = layout.fingers[0];
    let x = finger.x.unwrap();
    let y = finger.y.unwrap();
    assert_eq!((x.logical_min, x.logical_max, x.bits), (0, 4654, 16));
    assert_eq!((y.logical_min, y.logical_max), (0, 2730));
    assert!((x.extent_mm().unwrap() - 149.6).abs() < 0.1);
    assert!((y.extent_mm().unwrap() - 88.6).abs() < 0.1);
    assert!(finger.tip.is_some() && finger.confidence.is_some() && finger.contact_id.is_some());

    assert!(layout.contact_count.is_some());
    assert!(layout.buttons[0].is_some());
    assert_eq!(layout.input_mode.unwrap().report_id, 3);
    assert_eq!(layout.cert_blob.unwrap().report_id, 6);
    assert_eq!(layout.report_len(ReportKind::Feature, 6), 256);
    assert!(layout.surface_switch.is_some() && layout.button_switch.is_some());
}

#[test]
fn field_roundtrip() {
    let x = parse(&elan()).unwrap().fingers[0].x.unwrap();
    let mut report = [0u8; 16];
    x.set(&mut report, 1234);
    assert_eq!(x.get(&report), 1234);
}

#[test]
fn signed_field_extends_its_sign() {
    let field = Field {
        bit_offset: 4,
        bits: 4,
        logical_min: -8,
        ..Field::default()
    };
    assert_eq!(field.get(&[0xF0]), -1);
    assert_eq!(Field { bits: 0, ..field }.get(&[0xF0]), 0);
}

#[test]
fn oversized_item_is_bounded() {
    let finger_x = [
        0x05, 0x0D, 0x09, 0x05, 0xA1, 0x01, 0x09, 0x22, 0xA1, 0x02, 0x05, 0x01,
    ];
    let huge_fields = [0x77, 0xFF, 0xFF, 0xFF, 0xFF, 0x97, 0xFF, 0xFF, 0xFF, 0xFF];
    let descriptor = [&finger_x[..], &huge_fields, &[0x09, 0x30, 0x81, 0x02]].concat();
    let layout = parse(&descriptor).unwrap();
    assert_eq!(layout.fingers[0].x.unwrap().bits, 32);
    assert_eq!(layout.report_bits(ReportKind::Input, 0), u16::MAX);
}

#[test]
fn truncated_item_is_an_error() {
    assert_eq!(parse(&[0x26, 0xFF]).err(), Some(Error::Truncated));
}

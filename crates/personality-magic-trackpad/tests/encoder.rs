//! The encoder's reports, decoded the way Linux `hid-magicmouse.c` reads them.

use personality_magic_trackpad::{Encoder, MAX_REPORTS_PER_FRAME, Report};
use touch::{Contact, Frame};

const WIDTH_MM: f32 = 150.0;
const HEIGHT_MM: f32 = 90.0;
const FRAME_MS: u32 = 8;
const HEADER_LEN: usize = 12;
const RECORD_LEN: usize = 9;
const HEADER_BUTTON: usize = 1;
const HEADER_TOUCHING: usize = 7;
const NOT_TOUCHING: u8 = 2;
const START: u8 = 3;
const ACTIVE: u8 = 4;
const STOP: u8 = 7;
const THUMB: u8 = 1;
const INDEX: u8 = 2;
const PALM: u8 = 6;
const CLICK_PRESSURE: u8 = 0x78;
const MAX_PRESSURE: u8 = 0xFF;
const FORCE_HOLD_MS: u32 = 400;
const FORCE_RAMP_MS: u32 = 100;
const IDLE_TAIL_MS: u32 = 250;
const SIGN_EXTEND_13_BITS: u32 = 19;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Record {
    x: i32,
    y: i32,
    finger_type: u8,
    state: u8,
    /// Holds the major axis, the minor axis, the size and the pressure.
    shape: [u8; 4],
    identifier: u8,
}

fn records(report: &[u8]) -> Vec<Record> {
    let decode = |bytes: &[u8]| {
        let packed = u32::from_le_bytes(bytes[..4].try_into().unwrap());
        let signed = |field: u32| (field << SIGN_EXTEND_13_BITS) as i32 >> SIGN_EXTEND_13_BITS;
        Record {
            x: signed(packed),
            y: signed(packed >> 13),
            finger_type: (packed >> 26) as u8 & 7,
            state: (packed >> 29) as u8,
            shape: bytes[4..8].try_into().unwrap(),
            identifier: bytes[8] & 0x0F,
        }
    };
    report[HEADER_LEN..]
        .chunks(RECORD_LEN)
        .map(decode)
        .collect()
}

fn timestamp_ms(report: &[u8]) -> u32 {
    u32::from_le_bytes([report[9], report[10], report[11], 0]) >> 3
}

fn finger(id: u8, x_mm: f32, y_mm: f32) -> Contact {
    Contact {
        id,
        x_mm,
        y_mm,
        confident: true,
        ..Contact::default()
    }
}

fn frame(contacts: &[Contact]) -> Frame {
    Frame {
        contacts: contacts.iter().copied().collect(),
        ..Frame::default()
    }
}

fn click(contacts: &[Contact]) -> Frame {
    Frame {
        button: true,
        ..frame(contacts)
    }
}

/// Stamps the frames 8 ms apart.
struct Pad {
    encoder: Encoder,
    now_ms: u32,
}

impl Pad {
    fn new() -> Self {
        Self {
            encoder: Encoder::new(WIDTH_MM, HEIGHT_MM),
            now_ms: 1000,
        }
    }

    fn reports(&mut self, frame: &Frame) -> Vec<Report> {
        self.now_ms += FRAME_MS;
        let reports = self.encoder.encode(frame, self.now_ms);
        assert!(reports.len() <= MAX_REPORTS_PER_FRAME);
        reports.to_vec()
    }

    /// Returns the records of a frame that needs one report.
    fn records(&mut self, frame: &Frame) -> Vec<Record> {
        let reports = self.reports(frame);
        assert_eq!(reports.len(), 1);
        records(&reports[0])
    }
}

#[test]
fn jump_across_the_pad_stops_the_contact_and_starts_another() {
    let mut pad = Pad::new();
    let top_left = pad.records(&frame(&[finger(0, 0.0, 0.0)]));
    assert_eq!(top_left.len(), 1);
    let Record { x, y, state, .. } = top_left[0];
    assert_eq!((x, y, state), (-3678, 2478, START));

    let jumped = pad.records(&frame(&[finger(0, WIDTH_MM, HEIGHT_MM)]));
    assert_eq!(jumped.len(), 2);
    assert_eq!((jumped[0].state, jumped[0].identifier), (STOP, 1));
    assert_eq!((jumped[0].x, jumped[0].y), (-3678, 2478));
    assert_eq!((jumped[1].state, jumped[1].identifier), (START, 2));
    assert_eq!((jumped[1].x, jumped[1].y), (3934, -2587));
}

#[test]
fn palm_keeps_the_identifier_and_turns_back_into_the_finger() {
    let mut pad = Pad::new();
    let mut contact = finger(3, 40.0, 40.0);
    let landed = pad.records(&frame(&[contact]))[0];
    contact.confident = false;
    let palm = pad.records(&frame(&[contact]));
    assert_eq!(palm.len(), 1, "no stop when the confidence changes");
    assert_eq!((palm[0].state, palm[0].finger_type), (ACTIVE, PALM));
    assert_eq!(palm[0].identifier, landed.identifier);
    assert_eq!(palm[0].shape, [0xC0, 0xA0, 0x40, 0x20]);

    contact.confident = true;
    let again = pad.records(&frame(&[contact]))[0];
    assert_eq!(
        (again.state, again.finger_type),
        (ACTIVE, landed.finger_type)
    );
    assert_eq!(again.identifier, landed.identifier);
}

#[test]
fn finger_types_stay_and_identifiers_are_not_reused_at_once() {
    let mut pad = Pad::new();
    let (first, second) = (finger(0, 20.0, 20.0), finger(1, 40.0, 20.0));
    let both = pad.records(&frame(&[first, second]));
    assert_eq!([both[0].finger_type, both[1].finger_type], [2, 3]);

    let second_only = pad.records(&frame(&[second]));
    assert_eq!(
        (second_only[0].state, second_only[0].finger_type),
        (STOP, 2)
    );
    assert_eq!(
        (second_only[1].state, second_only[1].finger_type),
        (ACTIVE, 3)
    );

    let third = pad.records(&frame(&[second, finger(2, 60.0, 20.0)]));
    assert_eq!((third[1].state, third[1].finger_type), (START, 2));
    assert_eq!(third[1].identifier, 3);
}

#[test]
fn nearest_of_four_contacts_is_a_thumb_until_one_lifts() {
    let mut pad = Pad::new();
    let fingers = [
        finger(0, 20.0, 20.0),
        finger(1, 40.0, 18.0),
        finger(2, 60.0, 20.0),
    ];
    let mut four = fingers.to_vec();
    four.push(finger(3, 50.0, 70.0));
    let types = |records: &[Record]| records.iter().map(|r| r.finger_type).collect::<Vec<_>>();
    assert_eq!(types(&pad.records(&frame(&four))), [2, 3, 4, THUMB]);
    let three = pad.records(&frame(&fingers));
    assert_eq!(three[0].state, STOP);
    assert_eq!(types(&three[1..]), [2, 3, 4]);
}

#[test]
fn last_lift_sends_the_four_reports_of_voodooinput() {
    let mut pad = Pad::new();
    pad.reports(&frame(&[finger(0, 50.0, 50.0)]));
    let lift = pad.reports(&frame(&[]));
    assert_eq!(lift.len(), 4);
    let at_ms = timestamp_ms(&lift[0]);
    assert_eq!(lift[0][HEADER_TOUCHING], NOT_TOUCHING);
    let stop = records(&lift[0])[0];
    assert_eq!((stop.state, stop.shape), (STOP, [0; 4]));

    assert_eq!(lift[1][HEADER_LEN..], lift[0][HEADER_LEN..]);
    assert_eq!(timestamp_ms(&lift[1]), at_ms + 10);
    let cleared = Record {
        finger_type: 0,
        state: 0,
        ..stop
    };
    assert_eq!(records(&lift[2]), [cleared], "position bits stay");
    assert_eq!(timestamp_ms(&lift[2]), at_ms + 10);
    assert_eq!(lift[3].len(), HEADER_LEN);
    assert_eq!(timestamp_ms(&lift[3]), at_ms + 20);

    assert!(pad.reports(&frame(&[])).is_empty(), "nothing while idle");
    let next = pad.reports(&frame(&[finger(0, 50.0, 50.0)]));
    assert!(timestamp_ms(&next[0]) > at_ms + 20, "time never goes back");
}

#[test]
fn button_released_without_a_contact_is_reported() {
    let mut pad = Pad::new();
    assert_eq!(pad.reports(&click(&[]))[0][HEADER_BUTTON], 1);
    let release = pad.reports(&frame(&[]));
    assert_eq!(release.len(), 3, "no report with a cleared record");
    for report in release {
        assert_eq!(report[HEADER_BUTTON], 0);
        assert_eq!(report[HEADER_TOUCHING], NOT_TOUCHING);
    }
}

#[test]
fn scan_time_paces_the_reports_across_its_wrap() {
    let mut encoder = Encoder::new(WIDTH_MM, HEIGHT_MM);
    let mut at = |scan_time: u16, now_ms: u32| {
        let frame = Frame {
            scan_time_100us: Some(scan_time),
            ..frame(&[finger(0, 50.0, 50.0)])
        };
        timestamp_ms(&encoder.encode(&frame, now_ms)[0])
    };
    let start = at(65500, 5000);
    assert_eq!(at(44, 5020), start + 8, "80 units of 100 us, not 20 ms");
    assert_eq!(
        at(44, 5021),
        start + 9,
        "a repeated scan time still advances"
    );
    assert_eq!(
        at(50_044, 5029),
        start + 16,
        "an implausible step is not trusted"
    );
}

#[test]
fn measured_contact_sets_the_shape_within_the_limits() {
    let mut pad = Pad::new();
    let mut shape = |pressure: u8, size: (u8, u8)| {
        let contact = Contact {
            pressure: Some(pressure),
            size: Some(size),
            ..finger(0, 50.0, 40.0)
        };
        let record = pad.records(&frame(&[contact]))[0];
        assert_eq!(record.finger_type, INDEX);
        record.shape
    };
    assert_eq!(shape(30, (6, 5)), [6 * 16, 5 * 16, 20, 30]);
    assert_eq!(shape(18, (2, 3)), [0x50, 0x48, 0x14, 0x19], "light touch");
    assert_eq!(shape(86, (11, 8)), [0xA0, 8 * 16, 58, 86], "firm press");
    assert_eq!(shape(86, (255, 255)), [0xA0, 0x90, 0x40, 86], "no overflow");
}

#[test]
fn harder_press_raises_the_pressure_of_the_clicking_contact() {
    let mut pad = Pad::new();
    let mut pressure = |strength: u8| {
        let contact = Contact {
            pressure: Some(strength),
            size: Some((7, 6)),
            ..finger(0, 50.0, 40.0)
        };
        let record = pad.records(&click(&[contact]))[0];
        assert_eq!(record.finger_type, THUMB, "a clicking contact is a thumb");
        record.shape[3]
    };
    assert_eq!(pressure(30), CLICK_PRESSURE);
    assert_eq!(pressure(35), CLICK_PRESSURE + 5 * 16);
    assert_eq!(pressure(60), MAX_PRESSURE);
}

#[test]
fn click_held_still_ramps_to_a_force_click() {
    let pressure_at = |encoder: &mut Encoder, x_mm: f32, now_ms: u32| {
        let reports = encoder.encode(&click(&[finger(0, x_mm, 50.0)]), now_ms);
        records(&reports[0])[0].shape[3]
    };
    let mut still = Encoder::new(WIDTH_MM, HEIGHT_MM);
    let halfway = CLICK_PRESSURE + (MAX_PRESSURE - CLICK_PRESSURE) / 2;
    assert_eq!(pressure_at(&mut still, 50.0, 0), CLICK_PRESSURE);
    assert_eq!(
        pressure_at(&mut still, 50.0, FORCE_HOLD_MS - 1),
        CLICK_PRESSURE
    );
    assert_eq!(
        pressure_at(&mut still, 50.0, FORCE_HOLD_MS + FORCE_RAMP_MS / 2),
        halfway
    );
    assert_eq!(
        pressure_at(&mut still, 50.0, 2 * FORCE_HOLD_MS),
        MAX_PRESSURE
    );

    let mut moved = Encoder::new(WIDTH_MM, HEIGHT_MM);
    pressure_at(&mut moved, 50.0, 0);
    pressure_at(&mut moved, 52.0, FRAME_MS);
    assert_eq!(
        pressure_at(&mut moved, 50.0, 2 * FORCE_HOLD_MS),
        CLICK_PRESSURE
    );
}

#[test]
fn empty_reports_follow_a_lift_on_the_pad_clock() {
    let mut encoder = Encoder::new(WIDTH_MM, HEIGHT_MM);
    // run the pad's scan clock at half the firmware clock's rate
    let frame_at = |n: u16| Frame {
        scan_time_100us: Some(n * 40),
        ..frame(&[finger(0, 50.0, 40.0)])
    };
    for n in 0..200 {
        encoder.encode(&frame_at(n), u32::from(n) * FRAME_MS);
    }
    let lift_now_ms = 200 * FRAME_MS;
    assert!(
        encoder.idle_report(lift_now_ms).is_none(),
        "none during a touch"
    );
    let lift = encoder.encode(&frame(&[]), lift_now_ms);
    let lift_ms = timestamp_ms(&lift[0]);
    assert_eq!(lift_ms, 199 * 4 + 8, "the scan time paced the touch");

    let idle = encoder.idle_report(lift_now_ms + 40).unwrap();
    assert_eq!(
        (idle.len(), idle[HEADER_TOUCHING]),
        (HEADER_LEN, NOT_TOUCHING)
    );
    assert_eq!(timestamp_ms(&idle), lift_ms + 40);
    assert!(encoder.idle_report(lift_now_ms + IDLE_TAIL_MS).is_some());
    assert!(
        encoder
            .idle_report(lift_now_ms + IDLE_TAIL_MS + 1)
            .is_none()
    );
}

#[test]
fn repeated_pad_id_gets_one_record() {
    let mut pad = Pad::new();
    let twice = [finger(0, 50.0, 40.0), finger(0, 52.0, 40.0)];
    let landed = pad.records(&frame(&twice));
    assert_eq!(landed.len(), 1);
    assert_eq!((landed[0].state, landed[0].identifier), (START, 1));
}

#[test]
fn rewound_encoder_lifts_the_contact_the_host_still_has() {
    let mut pad = Pad::new();
    pad.reports(&frame(&[finger(0, 50.0, 50.0)]));
    let delivered = pad.encoder.clone();
    let missed = pad.reports(&frame(&[]));
    let missed_ms = timestamp_ms(&missed[3]);
    assert!(pad.reports(&frame(&[])).is_empty(), "no second lift");

    pad.encoder.rewind(&delivered);
    let again = pad.reports(&frame(&[]));
    assert_eq!(again.len(), 4);
    assert_eq!(records(&again[0])[0].state, STOP);
    assert!(timestamp_ms(&again[0]) > missed_ms, "time never goes back");
}

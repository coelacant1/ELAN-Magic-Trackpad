//! `init`, `run` and `Link` against a simulated XPS 9520 ELAN pad.
//!
//! Its feature reports: 2 contact count max, 3 input mode, 5 surface and button switch,
//! 6 certification blob, 7 latency mode, 0x0B to 0x0D ELAN firmware update, 0x0E vendor.

use std::future::Future;

use embassy_futures::block_on;
use embassy_futures::select::{Either, select};
use fixtures::elan_report_descriptor;
use i2c_mock::{ADDRESS, Bus, DESCRIPTOR_REGISTER, Delay, Event, Interrupt, Shared, input, until};
use pad_service::i2c_hid::I2cHid;
use pad_service::{InitError, Link, PadCommand, init, run};

type Pad = I2cHid<Bus, Interrupt, Delay>;

const MAX_INPUT_LEN: u16 = 32;
const CONTACT_COUNT_MAX: u8 = 2;
const INPUT_MODE: u8 = 3;
const SWITCHES: u8 = 5;
const CERT_BLOB: u8 = 6;
const LATENCY: u8 = 7;
const ELAN_FIRMWARE: [u8; 3] = [11, 12, 13];
const VENDOR: u8 = 14;
const FEATURE_LENS: [(u8, usize); 8] = [
    (CONTACT_COUNT_MAX, 1),
    (INPUT_MODE, 2),
    (SWITCHES, 2),
    (CERT_BLOB, 256),
    (LATENCY, 2),
    (11, 130),
    (13, 4),
    (VENDOR, 4),
];
/// Declares the surface and button switches (1 bit each) and padding.
const SWITCHES_IN_ONE_REPORT: &[u8] = &[
    0x85, SWITCHES, 0x09, 0x57, 0x09, 0x58, 0x75, 0x01, 0x95, 0x02, 0x25, 0x01, 0xB1, 0x02, 0x95,
    0x0E, 0xB1, 0x03,
];
const BUTTON_SWITCH_ALONE: u8 = 8;
const SWITCHES_IN_TWO_REPORTS: &[u8] = &[
    0x85,
    SWITCHES,
    0x09,
    0x57,
    0x75,
    0x01,
    0x95,
    0x01,
    0x25,
    0x01,
    0xB1,
    0x02,
    0x95,
    0x0F,
    0xB1,
    0x03,
    0x85,
    BUTTON_SWITCH_ALONE,
    0x09,
    0x58,
    0x95,
    0x01,
    0xB1,
    0x02,
    0x95,
    0x0F,
    0xB1,
    0x03,
];

fn pad_with(report_descriptor: Vec<u8>, max_input: u16) -> (Shared, Pad) {
    let state = i2c_mock::state(max_input);
    state.borrow_mut().report_descriptor = report_descriptor;
    for (id, len) in FEATURE_LENS {
        state.borrow_mut().features.insert(id, vec![0; len]);
    }
    let (bus, interrupt, delay) = (
        Bus(state.clone()),
        Interrupt(state.clone()),
        Delay(state.clone()),
    );
    let probe = I2cHid::probe(bus, interrupt, delay, ADDRESS, &[DESCRIPTOR_REGISTER]);
    let Ok(pad) = block_on(probe) else {
        panic!("probe failed");
    };
    (state, pad)
}

fn pad() -> (Shared, Pad) {
    pad_with(elan_report_descriptor(), MAX_INPUT_LEN)
}

fn ready(max_input: u16) -> (Shared, Pad, Link) {
    let (state, mut pad) = pad_with(elan_report_descriptor(), max_input);
    let link = Link::new();
    block_on(init(&mut pad, &link)).unwrap();
    state.borrow_mut().events.clear();
    (state, pad, link)
}

fn drive(pad: Pad, link: &Link, test: impl Future<Output = ()>) {
    block_on(async {
        match select(run(pad, link), test).await {
            Either::First(never) => match never {},
            Either::Second(()) => {}
        }
    })
}

fn cached(link: &Link, id: u8) -> Option<Vec<u8>> {
    let mut buf = [0u8; 300];
    let len = link.read_feature(id, &mut buf)?;
    Some(buf[..len].to_vec())
}

fn count(state: &Shared, event: &Event) -> usize {
    let events = &state.borrow().events;
    events.iter().filter(|logged| *logged == event).count()
}

fn set_reports(state: &Shared) -> Vec<(u8, Vec<u8>)> {
    let written = |event: &Event| match event {
        Event::SetReport { id, data } => Some((*id, data.clone())),
        _ => None,
    };
    state.borrow().events.iter().filter_map(written).collect()
}

fn queued_writes(link: &Link) -> Vec<(u8, Vec<u8>)> {
    let mut writes = Vec::new();
    while let Ok(PadCommand::WriteConfig { id, payload }) = link.commands.try_receive() {
        writes.push((id, payload.to_vec()));
    }
    writes
}

#[test]
fn init_configures_and_skips_vendor_reports() {
    let (state, mut pad) = pad();
    state
        .borrow_mut()
        .features
        .insert(CONTACT_COUNT_MAX, vec![5]);
    let link = Link::new();
    let info = block_on(init(&mut pad, &link)).unwrap();
    assert_eq!(info.layout.touch_report_id, Some(4));
    assert_eq!(state.borrow().features[&INPUT_MODE], [3, 0]);
    assert_eq!(state.borrow().features[&SWITCHES], [3, 0]);
    assert_eq!(count(&state, &Event::SetPower(true)), 1);
    for id in ELAN_FIRMWARE {
        assert_eq!(count(&state, &Event::GetReport(id)), 0);
        assert_eq!(cached(&link, id), None);
    }
    assert_eq!(cached(&link, CONTACT_COUNT_MAX), Some(vec![5]));
    assert_eq!(cached(&link, INPUT_MODE), Some(vec![3, 0]));
    assert_eq!(cached(&link, CERT_BLOB).unwrap().len(), 256);
    assert_eq!(cached(&link, VENDOR), Some(vec![0; 4]));
}

#[test]
fn init_enables_switches_in_separate_reports() {
    let mut descriptor = elan_report_descriptor();
    let len = SWITCHES_IN_ONE_REPORT.len();
    let at = descriptor
        .windows(len)
        .position(|part| part == SWITCHES_IN_ONE_REPORT);
    let at = at.unwrap();
    descriptor.splice(at..at + len, SWITCHES_IN_TWO_REPORTS.iter().copied());
    let (state, mut pad) = pad_with(descriptor, MAX_INPUT_LEN);
    state
        .borrow_mut()
        .features
        .insert(BUTTON_SWITCH_ALONE, vec![0; 2]);
    block_on(init(&mut pad, &Link::new())).unwrap();
    assert_eq!(state.borrow().features[&SWITCHES], [1, 0]);
    assert_eq!(state.borrow().features[&BUTTON_SWITCH_ALONE], [1, 0]);
}

#[test]
fn init_retries_required_features() {
    let (state, mut pad) = pad();
    let (empty, wrong_id) = (vec![2, 0], vec![3, 0, 9]);
    for id in [CONTACT_COUNT_MAX, CERT_BLOB] {
        let replies = [empty.clone(), wrong_id.clone()].into();
        state.borrow_mut().raw_replies.insert(id, replies);
    }
    assert!(block_on(init(&mut pad, &Link::new())).is_ok());
    assert_eq!(count(&state, &Event::GetReport(CERT_BLOB)), 3);
}

#[test]
fn init_fails_without_cert_blob_or_contact_count_max() {
    for id in [CERT_BLOB, CONTACT_COUNT_MAX] {
        let (state, mut pad) = pad();
        let empty = vec![2, 0];
        let replies = [empty.clone(), empty.clone(), empty].into();
        state.borrow_mut().raw_replies.insert(id, replies);
        let result = block_on(init(&mut pad, &Link::new()));
        assert!(matches!(result, Err(InitError::MissingFeature(missing)) if missing == id));
    }
}

#[test]
fn host_writes_are_restricted_to_config_reports() {
    assert!(!Link::new().write_feature(INPUT_MODE, &[3, 0]));
    let (_state, _pad, link) = ready(MAX_INPUT_LEN);
    assert!(!link.write_feature(SWITCHES, &[1]));
    let refused = [CONTACT_COUNT_MAX, CERT_BLOB, 11, 12, 13, VENDOR];
    for id in refused {
        assert!(!link.write_feature(id, &[1, 2, 3, 4]));
        assert!(!link.write_feature(id, &[1, 2]));
    }
    assert_eq!(queued_writes(&link), []);
    for id in [INPUT_MODE, SWITCHES, LATENCY] {
        assert!(link.write_feature(id, &[1, 0]));
        assert_eq!(cached(&link, id), Some(vec![1, 0]));
    }
    assert_eq!(queued_writes(&link).len(), 3);
}

#[test]
fn reset_host_state_restores_defaults() {
    let (_state, _pad, link) = ready(MAX_INPUT_LEN);
    let (surface_off, latency_high) = ([2, 0], [1, 0]);
    assert!(link.write_feature(SWITCHES, &surface_off));
    assert!(link.write_feature(LATENCY, &latency_high));
    queued_writes(&link);
    link.reset_host_state();
    assert_eq!(cached(&link, SWITCHES), Some(vec![3, 0]));
    assert_eq!(cached(&link, LATENCY), Some(vec![0, 0]));
    assert_eq!(cached(&link, INPUT_MODE), Some(vec![3, 0]));
    let expected = [(SWITCHES, vec![3, 0]), (LATENCY, vec![0, 0])];
    assert_eq!(queued_writes(&link), expected);
}

#[test]
fn device_reset_restores_configuration() {
    let (state, pad, link) = ready(MAX_INPUT_LEN);
    drive(pad, &link, async {
        assert!(link.write_feature(SWITCHES, &[2, 0]));
        assert!(link.write_feature(LATENCY, &[1, 0]));
        until(|| state.borrow().features[&LATENCY] == [1, 0]).await;
        {
            let mut pad = state.borrow_mut();
            pad.events.clear();
            pad.features.values_mut().for_each(|data| data.fill(0));
            let unprompted_reset = vec![0, 0];
            pad.inputs.push_back(unprompted_reset);
        }
        until(|| set_reports(&state).len() == 3).await;
    });
    let restored = [
        (INPUT_MODE, vec![3, 0]),
        (SWITCHES, vec![2, 0]),
        (LATENCY, vec![1, 0]),
    ];
    assert_eq!(set_reports(&state), restored);
    assert_eq!(count(&state, &Event::SetPower(true)), 0);
    assert_eq!(count(&state, &Event::Reset), 0);
}

#[test]
fn full_queue_drops_oldest_and_flags_it() {
    let (state, pad, link) = ready(MAX_INPUT_LEN);
    drive(pad, &link, async {
        for sequence in 0..20 {
            let report = input(&[4, sequence, 0, 0]);
            state.borrow_mut().inputs.push_back(report);
        }
        until(|| state.borrow().inputs.is_empty() && link.reports.len() == 16).await;
    });
    assert!(link.take_dropped());
    assert!(!link.take_dropped());
    assert_eq!(link.reports.try_receive().unwrap()[1], 4);
}

#[test]
fn oversized_reports_are_dropped_not_truncated() {
    let (state, pad, link) = ready(128);
    drive(pad, &link, async {
        state.borrow_mut().inputs.push_back(input(&[92; 70]));
        state.borrow_mut().inputs.push_back(input(&[4, 1, 2]));
        until(|| !link.reports.is_empty()).await;
    });
    assert_eq!(link.reports.try_receive().unwrap().as_slice(), [4, 1, 2]);
    assert!(link.reports.try_receive().is_err());
    assert!(!link.take_dropped());
}

#[test]
fn stuck_interrupt_still_serves_commands_then_recovers() {
    let (state, pad, link) = ready(MAX_INPUT_LEN);
    let mut reset_at_us = 0;
    drive(pad, &link, async {
        state.borrow_mut().interrupt_stuck = true;
        until(|| count(&state, &Event::InputRead) > 5).await;
        assert!(link.write_feature(LATENCY, &[1, 0]));
        until(|| state.borrow().features[&LATENCY] == [1, 0]).await;
        assert_eq!(count(&state, &Event::Reset), 0);
        until(|| count(&state, &Event::Reset) == 1).await;
        reset_at_us = state.borrow().now_us;
        until(|| set_reports(&state).len() == 4).await;
    });
    assert!(reset_at_us >= 5_000_000, "recovered after {reset_at_us} us");
    let restored = [
        (INPUT_MODE, vec![3, 0]),
        (SWITCHES, vec![3, 0]),
        (LATENCY, vec![1, 0]),
    ];
    assert_eq!(set_reports(&state)[1..], restored);
}

#[test]
fn repeated_errors_trigger_reinit() {
    const ERRORS_BEFORE_REINIT: u32 = 20;
    let (state, pad, link) = ready(MAX_INPUT_LEN);
    drive(pad, &link, async {
        state.borrow_mut().fail_next = ERRORS_BEFORE_REINIT;
        state.borrow_mut().inputs.push_back(input(&[4, 0, 0, 0]));
        until(|| count(&state, &Event::Reset) == 1).await;
        assert_eq!(state.borrow().fail_next, 0, "reset before the last error");
        until(|| set_reports(&state).len() == 3).await;
        state.borrow_mut().inputs.push_back(input(&[4, 7, 0, 0]));
        until(|| !link.reports.is_empty()).await;
    });
    assert_eq!(count(&state, &Event::Reset), 1);
    assert_eq!(count(&state, &Event::SetPower(true)), 1);
    assert_eq!(link.reports.try_receive().unwrap()[1], 7);
}

#[test]
fn reset_during_a_watch_restores_configuration() {
    let (state, pad, link) = ready(MAX_INPUT_LEN);
    drive(pad, &link, async {
        let watch = pad_service::diag::parse("watch 1").unwrap();
        link.commands.send(PadCommand::Diag(watch)).await;
        let mid_watch_us = state.borrow().now_us + 200_000;
        until(|| state.borrow().now_us >= mid_watch_us).await;
        let unprompted_reset = vec![0, 0];
        state.borrow_mut().inputs.push_back(unprompted_reset);
        until(|| !set_reports(&state).is_empty()).await;
    });
    assert_eq!(set_reports(&state)[0], (INPUT_MODE, vec![3, 0]));
}

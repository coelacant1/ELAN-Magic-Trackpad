//! The attribute tables and host requests, with the ELAN descriptor.

use ble_hid::{
    Attributes, Hid, MagicTrackpadReports, PtpReports, Reports, Table, TableMemory, WriteReply,
    add_gap, advertisement,
};
use embassy_futures::block_on;
use fixtures::elan_report_descriptor;
use i2c_mock::{ADDRESS, Bus, DESCRIPTOR_REGISTER, Delay, Interrupt};
use pad_service::i2c_hid::I2cHid;
use pad_service::{Link, PadCommand, PadInfo, init};
use personality_magic_trackpad::{Handshake, Surface};
use personality_ptp::{Observations, Requests};
use trouble_host::prelude::*;
use usb_support::DeviceState;

/// Names the input mode report, whose touchpad value is also 3.
const INPUT_MODE_REPORT: u8 = 3;
const FEATURE_LENS: [(u8, usize); 5] = [(2, 1), (INPUT_MODE_REPORT, 2), (5, 2), (6, 256), (7, 2)];

/// Initializes a simulated XPS 9520 pad, which fills the link's feature cache.
fn pad_and_link() -> (PadInfo, Link) {
    let state = i2c_mock::state(32);
    state.borrow_mut().report_descriptor = elan_report_descriptor();
    for (id, len) in FEATURE_LENS {
        state.borrow_mut().features.insert(id, vec![0; len]);
    }
    let (bus, interrupt, delay) = (
        Bus(state.clone()),
        Interrupt(state.clone()),
        Delay(state.clone()),
    );
    let probe = I2cHid::probe(bus, interrupt, delay, ADDRESS, &[DESCRIPTOR_REGISTER]);
    let Ok(mut pad) = block_on(probe) else {
        panic!("probe failed");
    };
    let link = Link::new();
    let info = block_on(init(&mut pad, &link)).unwrap();
    while link.commands.try_receive().is_ok() {}
    (info, link)
}

fn memory() -> &'static mut TableMemory {
    Box::leak(Box::new(TableMemory::new()))
}

/// Lists the value of every attribute with this 16-bit type.
fn values(table: &Table, uuid: Uuid) -> Vec<Vec<u8>> {
    let handles = (0..=table.len() as u16).filter(|&at| table.uuid(at) == Some(uuid));
    handles
        .map(|at| {
            let mut value = [0u8; 600];
            let len = table.read(at, 0, &mut value).unwrap();
            value[..len].to_vec()
        })
        .collect()
}

/// Finds the value handle of the report with this reference.
fn handle_of(table: &Table, report_id: u8, kind: u8) -> u16 {
    let reference = (0..=table.len() as u16).find(|&at| {
        let mut value = [0u8; 2];
        table.uuid(at) == Some(descriptors::REPORT_REFERENCE.into())
            && table.read(at, 0, &mut value) == Ok(2)
            && value == [report_id, kind]
    });
    let before = (0..reference.unwrap()).rev();
    let mut reports = before.filter(|&at| table.uuid(at) == Some(characteristic::REPORT.into()));
    reports.next().unwrap()
}

#[test]
fn the_touchpad_table_serves_both_report_maps() {
    let (pad, _) = pad_and_link();
    let mut table = Table::new();
    add_gap(&mut table).unwrap();
    let hid = Hid::precision_touchpad(&mut table, &pad, memory()).unwrap();
    assert_eq!(hid.mouse_keyboard_ids(), Some((0x20, 0x21)));
    assert!(hid.input(0x20).is_some() && hid.input(1).is_some());
    assert!(hid.input(0x22).is_none());

    let maps = values(&table, characteristic::REPORT_MAP.into());
    assert_eq!(maps.len(), 2);
    assert_eq!(maps[0], *pad.report_descriptor);
    assert_eq!(
        values(&table, characteristic::PNP_ID.into()),
        [[0x02, 0x09, 0x12, 0x01, 0x00, 0x00, 0x02]]
    );
}

#[test]
fn input_mode_is_accepted_with_or_without_the_report_id() {
    let (pad, link) = pad_and_link();
    let observations = Observations::new();
    let mut reports = PtpReports::new(Requests::new(&link, &pad, &observations), &pad);
    // the host selects touchpad mode, whose value equals the report ID
    for data in [&[3, 0][..], &[INPUT_MODE_REPORT, 3, 0]] {
        assert!(reports.set_feature(INPUT_MODE_REPORT, data), "{data:?}");
        let Ok(PadCommand::WriteConfig { id, payload }) = link.commands.try_receive() else {
            panic!("no write queued");
        };
        assert_eq!((id, &payload[..]), (INPUT_MODE_REPORT, &[3, 0][..]));
    }
    assert!(!reports.set_feature(INPUT_MODE_REPORT, &[3]));
}

#[test]
fn writes_are_answered_by_the_kind_of_attribute() {
    let (pad, link) = pad_and_link();
    let observations = Observations::new();
    let device = DeviceState::new();
    let mut table = Table::new();
    let hid = Hid::precision_touchpad(&mut table, &pad, memory()).unwrap();
    let reports = PtpReports::new(Requests::new(&link, &pad, &observations), &pad);
    let mut attributes = Attributes {
        hid: &hid,
        reports,
        device: &device,
    };

    let input_mode = handle_of(&table, INPUT_MODE_REPORT, 3);
    assert_eq!(
        attributes.write(input_mode, 0, &[3, 0]),
        WriteReply::Discard
    );
    assert_eq!(attributes.write(input_mode, 2, &[3, 0]), WriteReply::Reject);
    // a read answers with the mode the host chose, not the pad's
    assert!(attributes.read(&table, input_mode));
    let mut value = [0u8; 4];
    assert_eq!(table.read(input_mode, 0, &mut value), Ok(2));
    assert_eq!(value[..2], [3, 0]);

    let control_point = (0..=table.len() as u16)
        .find(|&at| table.uuid(at) == Some(characteristic::HID_CONTROL_POINT.into()))
        .unwrap();
    assert_eq!(attributes.write(control_point, 0, &[0]), WriteReply::Store);
    assert!(device.is_suspended());
    assert_eq!(attributes.write(control_point, 0, &[1]), WriteReply::Store);
    assert!(!device.is_suspended());
}

#[test]
fn the_magic_trackpad_table_declares_what_macos_reads() {
    let mut table = Table::new();
    let hid = Hid::magic_trackpad(&mut table, memory()).unwrap();
    assert_eq!(hid.mouse_keyboard_ids(), None);
    let maps = values(&table, characteristic::REPORT_MAP.into());
    assert_eq!(maps.len(), 3);
    // the padding after the mouse grows to the longest report
    assert!(
        maps[1]
            .windows(6)
            .any(|w| w == [0x95, 188, 0x75, 8, 0x81, 1])
    );
    assert!(maps[1].ends_with(&[0x85, 0xF1, 0x95, 2, 0x09, 0x0C, 0xB1, 0x02, 0xC0]));

    let handshake = Handshake::new();
    let surface = Surface {
        width: 10_000,
        height: 6_000,
    };
    let device = DeviceState::new();
    let requests = personality_magic_trackpad::Requests::new(surface, &handshake);
    let mut attributes = Attributes {
        hid: &hid,
        reports: MagicTrackpadReports(requests),
        device: &device,
    };
    let battery = handle_of(&table, 0x90, 1);
    assert!(attributes.read(&table, battery));
    let mut value = [0u8; 8];
    assert_eq!(table.read(battery, 0, &mut value), Ok(2));
    assert_eq!(value[..2], [0x05, 100]);
    let actuator = handle_of(&table, 0x53, 2);
    assert_eq!(attributes.write(actuator, 0, &[0; 4]), WriteReply::Discard);
}

#[test]
fn only_a_pairable_advertisement_is_discoverable() {
    let pairable = advertisement(true);
    let bonded = advertisement(false);
    assert_eq!(pairable[..7], [2, 1, 0x06, 3, 2, 0x12, 0x18]);
    assert_eq!(bonded[2], 0x04);
    assert_eq!(pairable[7..], bonded[7..]);
    assert_eq!(&pairable[9..], b"XPS Touchpad");
}

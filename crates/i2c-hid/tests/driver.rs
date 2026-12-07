use embassy_futures::block_on;
use i2c_hid::{Error, I2cHid, Input, ReportType};
use i2c_mock::{ADDRESS, Bus, DESCRIPTOR_REGISTER, Delay, Event, Interrupt, Shared, input};

type Device = I2cHid<Bus, Interrupt, Delay>;

const MAX_INPUT_LEN: u16 = 16;

fn setup() -> (Shared, Device) {
    let state = i2c_mock::state(MAX_INPUT_LEN);
    let (bus, interrupt, delay) = (
        Bus(state.clone()),
        Interrupt(state.clone()),
        Delay(state.clone()),
    );
    let probe = I2cHid::probe(bus, interrupt, delay, ADDRESS, &[DESCRIPTOR_REGISTER]);
    let Ok(device) = block_on(probe) else {
        panic!("probe failed");
    };
    (state, device)
}

#[test]
fn read_input_distinguishes_reset_empty_report() {
    let (state, mut device) = setup();
    let mut buf = [0u8; 64];
    let inputs = [
        vec![0, 0],
        vec![0xFF, 0xFF],
        vec![2, 0],
        input(&[4, 1, 2, 3]),
    ];
    state.borrow_mut().inputs.extend(inputs);
    assert_eq!(block_on(device.read_input(&mut buf)), Ok(Input::Reset));
    assert_eq!(block_on(device.read_input(&mut buf)), Ok(Input::Empty));
    assert_eq!(block_on(device.read_input(&mut buf)), Ok(Input::Empty));
    assert_eq!(
        block_on(device.read_input(&mut buf)),
        Ok(Input::Report(&[4, 1, 2, 3][..]))
    );
    state.borrow_mut().inputs.push_back(vec![40, 0]);
    assert_eq!(
        block_on(device.read_input(&mut buf)),
        Err(Error::BadLength(40))
    );
}

#[test]
fn read_input_clamps_to_buffer() {
    let (state, mut device) = setup();
    let mut smaller_than_max_input = [0u8; 8];
    let mut read = |report: Vec<u8>| {
        state.borrow_mut().inputs.push_back(report);
        block_on(device.read_input(&mut smaller_than_max_input)).map(|input| match input {
            Input::Report(data) => data.to_vec(),
            other => panic!("expected a report, got {other:?}"),
        })
    };
    assert_eq!(read(input(&[4, 9, 9])), Ok(vec![4, 9, 9]));
    let too_long_for_buffer = input(&[4; 12]);
    assert_eq!(read(too_long_for_buffer), Err(Error::BufferTooSmall));
    assert_eq!(read(input(&[4, 7])), Ok(vec![4, 7]));
}

#[test]
fn reset_has_no_power_on_after_and_waits_for_zero_length() {
    let (state, mut device) = setup();
    let left_over_from_warm_reboot = input(&[4, 1, 1]);
    let arriving_ahead_of_ack = input(&[4, 2, 2]);
    state
        .borrow_mut()
        .inputs
        .push_back(left_over_from_warm_reboot);
    state.borrow_mut().pre_ack = vec![arriving_ahead_of_ack, vec![0xFF, 0xFF]];
    block_on(device.power_on_and_reset()).unwrap();
    let state = state.borrow();
    assert_eq!(
        state.events,
        [
            Event::SetPower(true),
            Event::InputRead, // drain
            Event::Reset,
            Event::InputRead, // real report, discarded
            Event::InputRead, // no data
            Event::InputRead, // 0x0000 ack
        ]
    );
    assert!(state.inputs.is_empty());
}

#[test]
fn reset_ack_timeout_continues() {
    let (state, mut device) = setup();
    state.borrow_mut().ack_reset = false;
    block_on(device.power_on_and_reset()).unwrap();
    let state = state.borrow();
    assert!(state.now_us >= 1_000_000, "waited {} us", state.now_us);
    let power_ons = state
        .events
        .iter()
        .filter(|event| **event == Event::SetPower(true));
    assert_eq!(power_ons.count(), 1);
}

#[test]
fn set_power_retries_once_then_settles() {
    let (state, mut device) = setup();
    state.borrow_mut().fail_next = 1;
    block_on(device.set_power(true)).unwrap();
    assert_eq!(state.borrow().events, [Event::SetPower(true)]);
    assert!(state.borrow().now_us >= 60_500);

    state.borrow_mut().fail_next = 2;
    assert!(matches!(
        block_on(device.set_power(true)),
        Err(Error::I2c(_))
    ));
}

#[test]
fn get_report_validates() {
    let (state, mut device) = setup();
    let mut buf = [0u8; 8];
    let mut get =
        || block_on(device.get_report(ReportType::Feature, 2, &mut buf)).map(<[u8]>::to_vec);
    state.borrow_mut().features.insert(2, vec![5]);
    assert_eq!(get(), Ok(vec![5]));

    let (empty, wrong_id, no_data) = (vec![2, 0, 9, 9], vec![4, 0, 3, 1], vec![0xFF, 0xFF, 0]);
    let replies = [empty, wrong_id, no_data].into();
    state.borrow_mut().raw_replies.insert(2, replies);
    assert_eq!(get(), Ok(vec![]));
    assert_eq!(get(), Err(Error::WrongReportId(3)));
    assert_eq!(get(), Ok(vec![]));
}

#[test]
fn report_ids_from_15_use_the_extra_byte() {
    let (state, mut device) = setup();
    block_on(device.set_report(ReportType::Feature, 0x20, &[1, 2])).unwrap();
    let written = Event::SetReport {
        id: 0x20,
        data: vec![1, 2],
    };
    assert_eq!(state.borrow().events, [written]);
}

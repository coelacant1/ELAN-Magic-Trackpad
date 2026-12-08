//! The boot search and the console lines, against a simulated pad.

use embassy_futures::block_on;
use fixtures::elan_report_descriptor;
use i2c_mock::{ADDRESS, Bus, Delay, Interrupt, Shared};
use pad_service::{BusState, Link, PadCommand, PadInfo, find, wait_for_pad};

const SCAN_ADDRESSES: u32 = 0x78 - 0x08;
const BUS: BusState = BusState {
    mode: "400 kHz",
    sda_high: true,
    scl_high: false,
};

fn parts(failing_operations: u32) -> (Shared, (Bus, Interrupt, Delay)) {
    let state = i2c_mock::state(32);
    state.borrow_mut().fail_next = failing_operations;
    let parts = (
        Bus(state.clone()),
        Interrupt(state.clone()),
        Delay(state.clone()),
    );
    (state, parts)
}

#[test]
fn find_gives_the_bus_back_after_two_scans() {
    let (state, silent) = parts(u32::MAX);
    assert!(block_on(find(silent)).is_err());
    assert_eq!(u32::MAX - state.borrow().fail_next, 2 * SCAN_ADDRESSES);
    assert_eq!(state.borrow().now_us, 2_000_000);

    let (_, answering) = parts(0);
    let pad = block_on(find(answering)).ok().expect("a pad");
    assert_eq!(pad.address(), ADDRESS);
}

#[test]
fn waiting_ends_with_the_first_answer() {
    let (state, late) = parts(7 * SCAN_ADDRESSES);
    block_on(wait_for_pad(late, &BUS));
    assert_eq!(state.borrow().now_us, 8_000_000);
    assert_eq!(
        BUS.to_string(),
        "400 kHz, idle SDA high SCL low (unpowered or shorted?)"
    );
}

#[test]
fn console_lines_wait_for_the_pad() {
    let report_descriptor = elan_report_descriptor();
    let pad = PadInfo {
        layout: hid_descriptor::parse(&report_descriptor).unwrap(),
        report_descriptor: heapless::Vec::from_slice(&report_descriptor).unwrap(),
        extras: Default::default(),
    };
    let link = Link::new();
    let (_, (_, _, mut delay)) = parts(0);
    let mut run = |pad, line| block_on(link.console_line(pad, line, &mut delay, ""));

    run(None, "inject 1 hold 8");
    run(None, "raw on");
    run(Some(&pad), "nonsense");
    run(Some(&pad), "inject 99");
    assert!(link.commands.is_empty() && link.reports.is_empty());

    run(Some(&pad), "raw on");
    assert!(matches!(
        link.commands.try_receive(),
        Ok(PadCommand::Diag(_))
    ));
    run(Some(&pad), " inject 1 hold 8 ");
    assert!(!link.reports.is_empty());
}

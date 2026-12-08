//! The personality's run loop against a simulated XPS 9520 pad and a recording host.
//!
//! The pad's input mode is feature report 3 and its touch report is input report 4. The
//! mock clock is shared, so the tests take turns.

use std::cell::{Cell, RefCell};
use std::future::{Future, poll_fn};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::Poll;

use bridge_core::boot::BootRequest;
use bridge_core::mousekb::REPORT_ID_MOUSE;
use bridge_core::{HostOs, Outcome, ReportSink, Variant};
use embassy_futures::select::{Either, select};
use embassy_futures::{block_on, yield_now};
use embassy_time::{Duration, MockDriver};
use embassy_usb::Handler;
use embassy_usb::class::hid::{ReportId, RequestHandler};
use embassy_usb::control::OutResponse;
use fixtures::elan_report_descriptor;
use gestures::buttons;
use hid_descriptor::ReportKind;
use i2c_mock::{ADDRESS, Bus, DESCRIPTOR_REGISTER, Delay, Interrupt};
use pad_service::i2c_hid::I2cHid;
use pad_service::{Link, PadCommand, PadInfo, RawReport, init};
use personality_ptp::{Observations, Options, PtpPersonality, Requests};
use usb_support::{Bridge, DeviceState, DeviceStateHandler};

const MAX_INPUT_LEN: u16 = 32;
const INPUT_MODE: u8 = 3;
const MODE_MOUSE: u8 = 0;
const MODE_TOUCHPAD: u8 = 3;
const FEATURE_LENS: [(u8, usize); 5] = [(2, 1), (INPUT_MODE, 2), (5, 2), (6, 256), (7, 2)];
const TICK_MS: u64 = 4;
const FRAME_MS: u64 = 8;
/// Outlasts the time a tap holds the left button for a drag.
const TAP_HOLD_MS: u64 = 200;
const WRITE_TIMEOUT_MS: u64 = 50;
const FRAME_SCAN_TIME: i32 = 80;
const LIFT_SCAN_TIME_STEP: i32 = 100;
const X: i32 = 1500;
const Y: i32 = 900;
const SIZE_NOT_MEASURED: i32 = 0xFF;
const DETECT_MAC_AFTER_MS: u32 = 1000;
const BOOTLOADER_HOLD_MS: u64 = 3000;

static CLOCK: Mutex<()> = Mutex::new(());

/// Records each interface's reports; a stalled interface takes none.
#[derive(Default)]
struct Host {
    touchpad: Interface,
    mouse_keyboard: Interface,
}

#[derive(Default)]
struct Interface {
    received: RefCell<Vec<Vec<u8>>>,
    is_stalled: Cell<bool>,
}

impl Interface {
    fn take(&self) -> Vec<Vec<u8>> {
        self.received.take()
    }
}

impl ReportSink for &Interface {
    async fn send(&mut self, report: &[u8]) -> bool {
        poll_fn(|_| match self.is_stalled.get() {
            true => Poll::Pending,
            false => Poll::Ready(()),
        })
        .await;
        self.received.borrow_mut().push(report.to_vec());
        true
    }
}

struct Rig {
    link: Link,
    pad: PadInfo,
    device: DeviceState,
    observations: Observations,
    host: Host,
    _clock: MutexGuard<'static, ()>,
}

impl Rig {
    /// Starts with a configured host at time zero.
    fn new() -> Self {
        let clock = CLOCK.lock().unwrap_or_else(PoisonError::into_inner);
        MockDriver::get().reset();
        let state = i2c_mock::state(MAX_INPUT_LEN);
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
        let pad = block_on(init(&mut pad, &link)).unwrap();
        let device = DeviceState::new();
        DeviceStateHandler(&device).configured(true);
        Self {
            link,
            pad,
            device,
            observations: Observations::new(),
            host: Host::default(),
            _clock: clock,
        }
    }

    /// Runs the personality beside `script` and returns the outcome, if it stopped.
    fn run(&self, detect_mac_after_ms: Option<u32>, script: impl Future) -> Option<Outcome> {
        let bridge = Bridge {
            link: &self.link,
            pad: &self.pad,
            device: &self.device,
        };
        let options = Options {
            host: HostOs::Unknown,
            detect_mac_after_ms,
            pairing_gesture: false,
        };
        let (touchpad, mouse_keyboard) = (&self.host.touchpad, &self.host.mouse_keyboard);
        let personality = PtpPersonality::new(
            touchpad,
            mouse_keyboard,
            bridge,
            &self.observations,
            options,
        );
        match block_on(select(personality.run(), script)) {
            Either::First(outcome) => Some(outcome),
            Either::Second(_) => None,
        }
    }

    fn requests(&self) -> Requests<'_> {
        Requests::new(&self.link, &self.pad, &self.observations)
    }

    fn usb(&self) -> DeviceStateHandler<'_> {
        DeviceStateHandler(&self.device)
    }

    /// Writes the input mode as a USB host does, report ID first.
    ///
    /// Waits one tick for the mode to change and one for the gesture reports left.
    async fn set_input_mode(&self, mode: u8) {
        let id = ReportId::Feature(INPUT_MODE);
        let response = self.requests().set_report(id, &[INPUT_MODE, mode, 0]);
        assert!(matches!(response, OutResponse::Accepted));
        pass_ms(2 * TICK_MS).await;
    }

    /// Builds the report for frame `n` of a finger moving right.
    fn touch(&self, n: i32, tip: bool, button: bool) -> RawReport {
        let layout = &self.pad.layout;
        let id = layout.touch_report_id.unwrap();
        let finger = layout.fingers[0];
        let fields = [
            (finger.tip, tip.into()),
            (finger.confidence, 1),
            (finger.x, X + n),
            (finger.y, Y),
            (layout.contact_count, 1),
            (layout.scan_time, n * FRAME_SCAN_TIME),
            (layout.buttons[0], button.into()),
            (self.pad.extras.size, SIZE_NOT_MEASURED),
        ];
        let mut report = vec![0; 1 + layout.report_len(ReportKind::Input, id)];
        report[0] = id;
        for (field, value) in fields {
            field.unwrap().set(&mut report[1..], value);
        }
        RawReport::from_slice(&report).unwrap()
    }

    /// Builds a pressed four finger frame, one finger per report.
    fn four_finger_click(&self) -> [RawReport; 4] {
        let layout = &self.pad.layout;
        core::array::from_fn(|finger| {
            let mut report = self.touch(0, true, true);
            let data = &mut report[1..];
            let slot = layout.fingers[0];
            slot.contact_id.unwrap().set(data, finger as i32);
            let count = if finger == 0 { 4 } else { 0 };
            layout.contact_count.unwrap().set(data, count);
            report
        })
    }

    /// Queues one of the pad's reports and waits one frame interval.
    async fn feed(&self, report: &RawReport) {
        self.link.reports.try_send(report.clone()).unwrap();
        pass_ms(FRAME_MS).await;
    }

    fn mouse_buttons(&self) -> Vec<u8> {
        let reports = self.host.mouse_keyboard.take();
        let mouse = reports.iter().filter(|report| report[0] == REPORT_ID_MOUSE);
        mouse.map(|report| report[1]).collect()
    }
}

async fn pass_ms(ms: u64) {
    for _ in 0..ms {
        MockDriver::get().advance(Duration::from_millis(1));
        yield_now().await;
    }
}

#[test]
fn host_input_mode_selects_gestures_or_passthrough() {
    let rig = Rig::new();
    let outcome = rig.run(None, async {
        for n in 0..10 {
            rig.feed(&rig.touch(10 * n, true, false)).await;
        }
        assert!(rig.host.touchpad.take().is_empty());
        assert!(!rig.host.mouse_keyboard.take().is_empty(), "pointer moves");

        rig.set_input_mode(MODE_TOUCHPAD).await;
        assert_eq!(rig.device.host(), HostOs::Windows);
        rig.host.mouse_keyboard.take();
        let report = rig.touch(100, true, false);
        rig.feed(&report).await;
        assert_eq!(rig.host.touchpad.take(), [report.to_vec()]);
        assert!(rig.host.mouse_keyboard.take().is_empty());
    });
    assert_eq!(outcome, None);
}

#[test]
fn entering_passthrough_releases_the_held_button() {
    let rig = Rig::new();
    rig.run(None, async {
        rig.feed(&rig.touch(0, true, false)).await;
        rig.feed(&rig.touch(1, true, true)).await;
        assert_eq!(rig.mouse_buttons().last(), Some(&buttons::LEFT));
        rig.set_input_mode(MODE_TOUCHPAD).await;
        assert_eq!(rig.mouse_buttons(), [0]);
    });
}

#[test]
fn lift_a_stalled_host_missed_is_sent_again() {
    let rig = Rig::new();
    rig.run(None, async {
        rig.set_input_mode(MODE_TOUCHPAD).await;
        rig.feed(&rig.touch(0, true, false)).await;
        assert_eq!(rig.host.touchpad.take().len(), 1);

        rig.host.touchpad.is_stalled.set(true);
        rig.feed(&rig.touch(1, false, false)).await;
        pass_ms(2 * WRITE_TIMEOUT_MS).await;
        rig.host.touchpad.is_stalled.set(false);
        pass_ms(WRITE_TIMEOUT_MS).await;

        let layout = &rig.pad.layout;
        let (finger, scan_time) = (layout.fingers[0], layout.scan_time.unwrap());
        let lifts = rig.host.touchpad.take();
        let [lift] = &lifts[..] else {
            panic!("expected one lift, got {lifts:02x?}");
        };
        assert_eq!(finger.tip.unwrap().get(&lift[1..]), 0);
        assert_eq!(finger.x.unwrap().get(&lift[1..]), X);
        assert_eq!(layout.contact_count.unwrap().get(&lift[1..]), 1);
        assert_eq!(scan_time.get(&lift[1..]), LIFT_SCAN_TIME_STEP);
    });
}

#[test]
fn resume_lifts_the_contacts_the_host_held() {
    let rig = Rig::new();
    rig.run(None, async {
        rig.set_input_mode(MODE_TOUCHPAD).await;
        rig.feed(&rig.touch(0, true, false)).await;
        rig.usb().suspended(true);
        rig.feed(&rig.touch(1, false, false)).await;
        assert_eq!(
            rig.host.touchpad.take().len(),
            1,
            "suspended host gets none"
        );

        rig.usb().suspended(false);
        pass_ms(TICK_MS).await;
        let tip = rig.pad.layout.fingers[0].tip.unwrap();
        let lifts = rig.host.touchpad.take();
        assert_eq!(lifts.len(), 1);
        assert_eq!(tip.get(&lifts[0][1..]), 0);
    });
}

#[test]
fn suspended_host_is_woken_while_gesture_reports_wait() {
    let rig = Rig::new();
    rig.run(None, async {
        rig.usb().remote_wakeup_enabled(true);
        rig.feed(&rig.touch(0, true, false)).await;
        rig.feed(&rig.touch(0, false, false)).await;
        assert_eq!(rig.mouse_buttons(), [buttons::LEFT], "tap presses");

        rig.usb().suspended(true);
        rig.host.mouse_keyboard.is_stalled.set(true);
        pass_ms(TAP_HOLD_MS).await;
        rig.feed(&rig.touch(1, true, false)).await;
        let wake = select(rig.device.wait_wake_request(), yield_now()).await;
        assert!(matches!(wake, Either::First(())), "touch wakes the host");

        rig.usb().suspended(false);
        rig.host.mouse_keyboard.is_stalled.set(false);
        pass_ms(TICK_MS).await;
        assert_eq!(rig.mouse_buttons(), [0], "tap releases after the resume");
    });
}

#[test]
fn only_a_host_without_feature_requests_reboots_as_mac_trackpad() {
    let mac = Outcome::Reboot(BootRequest {
        variant: Variant::MacTrackpad,
        host: HostOs::MacOs,
    });
    let wait = pass_ms(u64::from(DETECT_MAC_AFTER_MS) + TICK_MS);
    assert_eq!(Rig::new().run(Some(DETECT_MAC_AFTER_MS), wait), Some(mac));

    let rig = Rig::new();
    let outcome = rig.run(Some(DETECT_MAC_AFTER_MS), async {
        pass_ms(u64::from(DETECT_MAC_AFTER_MS) - TICK_MS).await;
        let mut buf = [0; 3];
        let id = ReportId::Feature(INPUT_MODE);
        assert_eq!(rig.requests().get_report(id, &mut buf), Some(3));
        pass_ms(2 * TICK_MS).await;
    });
    assert_eq!(outcome, None);
}

#[test]
fn bootloader_hold_works_while_the_host_drives_the_touchpad() {
    let rig = Rig::new();
    let outcome = rig.run(None, async {
        rig.set_input_mode(MODE_TOUCHPAD).await;
        for _ in 0..=BOOTLOADER_HOLD_MS / (4 * FRAME_MS) + 1 {
            for report in rig.four_finger_click() {
                rig.feed(&report).await;
            }
        }
    });
    assert_eq!(outcome, Some(Outcome::Bootloader));
}

fn host_mode(rig: &Rig) -> u8 {
    let mut buf = [0; 3];
    assert_eq!(rig.requests().get_feature(INPUT_MODE, &mut buf), Some(3));
    buf[1]
}

fn pad_writes(rig: &Rig) -> Vec<(u8, Vec<u8>)> {
    let mut writes = Vec::new();
    while let Ok(PadCommand::WriteConfig { id, payload }) = rig.link.commands.try_receive() {
        writes.push((id, payload.to_vec()));
    }
    writes
}

#[test]
fn host_mode_is_answered_while_the_pad_stays_in_touchpad_mode() {
    let rig = Rig::new();
    let mut requests = rig.requests();
    for mode in [MODE_TOUCHPAD, MODE_MOUSE] {
        assert!(
            requests.set_feature(INPUT_MODE, &[mode, 0]),
            "payload without ID"
        );
        assert_eq!(host_mode(&rig), mode);
        assert_eq!(pad_writes(&rig), [(INPUT_MODE, vec![MODE_TOUCHPAD, 0])]);
    }
}

#[test]
fn refused_write_keeps_the_host_mode() {
    let rig = Rig::new();
    let mut requests = rig.requests();
    assert!(requests.set_feature(INPUT_MODE, &[MODE_TOUCHPAD, 0]));
    for wrong_length in [&[][..], &[MODE_MOUSE], &[MODE_MOUSE, 0, 0]] {
        assert!(!requests.set_feature(INPUT_MODE, wrong_length));
    }
    assert_eq!(host_mode(&rig), MODE_TOUCHPAD);
}

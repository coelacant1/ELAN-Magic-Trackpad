//! The personality's run loop against a simulated XPS 9520 pad and a recording host.
//!
//! The pad's touch report is input report 4. The mock clock is shared, so the tests take
//! turns.

use std::cell::{Cell, RefCell};
use std::future::{Future, poll_fn};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::Poll;

use bridge_core::boot::BootRequest;
use bridge_core::{HostOs, Outcome, ReportSink, Variant};
use embassy_futures::select::{Either, select};
use embassy_futures::{block_on, yield_now};
use embassy_time::{Duration, MockDriver};
use embassy_usb::Handler;
use embassy_usb::class::hid::{ReportId, RequestHandler};
use embassy_usb::control::OutResponse;
use fixtures::elan_report_descriptor;
use hid_descriptor::ReportKind;
use i2c_mock::{ADDRESS, Bus, DESCRIPTOR_REGISTER, Delay, Interrupt};
use pad_service::i2c_hid::I2cHid;
use pad_service::{Link, PadInfo, RawReport, init};
use personality_magic_trackpad::{Handshake, MagicTrackpad, Options, Requests, surface};
use usb_support::{Bridge, DeviceState, DeviceStateHandler};

const MAX_INPUT_LEN: u16 = 32;
const FEATURE_LENS: [(u8, usize); 5] = [(2, 1), (3, 2), (5, 2), (6, 256), (7, 2)];
const TICK_MS: u64 = 8;
const FRAME_MS: u64 = 8;
const WRITE_TIMEOUT_MS: u64 = 50;
const IDLE_TAIL_MS: u64 = 250;
const GIVE_UP_AFTER_MS: u32 = 1000;
const FRAME_SCAN_TIME: i32 = 80;
const X: i32 = 1500;
const Y: i32 = 900;
const SIZE_NOT_MEASURED: i32 = 0xFF;
const MULTITOUCH_REPORT: u8 = 0x02;
const SURFACE_REPORT: u8 = 0xD9;
const SURFACE_REPORT_LEN: usize = 17;
const HEADER_LEN: usize = 12;
const RECORD_LEN: usize = 9;
const HEADER_BUTTON: usize = 1;
const LIFT_REPORTS: usize = 4;
const STATE_SHIFT: u8 = 5;
const START: u8 = 3;
const STOP: u8 = 7;

static CLOCK: Mutex<()> = Mutex::new(());

/// Records the multitouch reports; a stalled host takes none.
#[derive(Default)]
struct Host {
    received: RefCell<Vec<Vec<u8>>>,
    is_stalled: Cell<bool>,
}

impl Host {
    fn take(&self) -> Vec<Vec<u8>> {
        self.received.take()
    }
}

impl ReportSink for &Host {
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

/// Returns the state of the report's only record.
fn state(report: &[u8]) -> u8 {
    assert_eq!(report[0], MULTITOUCH_REPORT);
    assert_eq!(report.len(), HEADER_LEN + RECORD_LEN);
    report[HEADER_LEN + 3] >> STATE_SHIFT
}

struct Rig {
    link: Link,
    pad: PadInfo,
    device: DeviceState,
    handshake: Handshake,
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
            handshake: Handshake::new(),
            host: Host::default(),
            _clock: clock,
        }
    }

    /// Runs the personality beside `script` and returns the outcome, if it stopped.
    fn run(&self, give_up_after_ms: Option<u32>, script: impl Future) -> Option<Outcome> {
        let bridge = Bridge {
            link: &self.link,
            pad: &self.pad,
            device: &self.device,
        };
        let options = Options {
            give_up_after_ms,
            pairing_gesture: false,
        };
        let personality = MagicTrackpad::new(&self.host, bridge, &self.handshake, options);
        match block_on(select(personality.run(), script)) {
            Either::First(outcome) => Some(outcome),
            Either::Second(_) => None,
        }
    }

    fn requests(&self) -> Requests<'_> {
        Requests::new(surface(&self.pad), &self.handshake)
    }

    fn usb(&self) -> DeviceStateHandler<'_> {
        DeviceStateHandler(&self.device)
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

    /// Queues one of the pad's reports and waits one frame interval.
    async fn feed(&self, report: &RawReport) {
        self.link.reports.try_send(report.clone()).unwrap();
        pass_ms(FRAME_MS).await;
    }
}

async fn pass_ms(ms: u64) {
    for _ in 0..ms {
        MockDriver::get().advance(Duration::from_millis(1));
        yield_now().await;
    }
}

#[test]
fn touch_starts_a_contact_and_empty_reports_follow_its_lift() {
    let rig = Rig::new();
    let outcome = rig.run(None, async {
        rig.feed(&rig.touch(0, true, false)).await;
        let started = rig.host.take();
        assert_eq!(started.len(), 1);
        assert_eq!(state(&started[0]), START);

        rig.feed(&rig.touch(1, false, false)).await;
        let lift = rig.host.take();
        assert_eq!(lift.len(), LIFT_REPORTS + 1, "the lift and one idle report");
        assert_eq!(state(&lift[0]), STOP);

        pass_ms(IDLE_TAIL_MS).await;
        let idle = rig.host.take();
        assert!(idle.len() > 20, "about one empty report per tick");
        assert!(idle.iter().all(|report| report.len() == HEADER_LEN));
        pass_ms(IDLE_TAIL_MS).await;
        assert!(rig.host.take().is_empty(), "the tail has ended");
    });
    assert_eq!(outcome, None);
}

#[test]
fn lift_a_stalled_host_missed_is_sent_again() {
    let rig = Rig::new();
    rig.run(None, async {
        rig.feed(&rig.touch(0, true, true)).await;
        assert_eq!(rig.host.take().len(), 1);

        rig.host.is_stalled.set(true);
        rig.feed(&rig.touch(1, false, false)).await;
        pass_ms(2 * WRITE_TIMEOUT_MS).await;
        assert!(rig.host.take().is_empty());
        rig.host.is_stalled.set(false);
        pass_ms(WRITE_TIMEOUT_MS).await;

        let lift = rig.host.take();
        assert!(lift.len() >= LIFT_REPORTS, "got {lift:02x?}");
        assert_eq!(state(&lift[0]), STOP);
        assert_eq!(lift[0][HEADER_BUTTON], 0, "the button is released too");
        let after_lift = &lift[LIFT_REPORTS..];
        assert!(after_lift.iter().all(|report| report.len() == HEADER_LEN));
    });
}

#[test]
fn resume_lifts_the_contact_that_left_while_the_host_slept() {
    let rig = Rig::new();
    rig.run(None, async {
        rig.usb().remote_wakeup_enabled(true);
        rig.feed(&rig.touch(0, true, true)).await;
        assert_eq!(rig.host.take().len(), 1);

        rig.usb().suspended(true);
        rig.feed(&rig.touch(1, true, true)).await;
        let wake = select(rig.device.wait_wake_request(), yield_now()).await;
        assert!(matches!(wake, Either::First(())), "touch wakes the host");
        rig.feed(&rig.touch(2, false, false)).await;
        assert!(rig.host.take().is_empty(), "a suspended host gets none");

        rig.usb().suspended(false);
        pass_ms(TICK_MS).await;
        let lift = rig.host.take();
        assert!(lift.len() >= LIFT_REPORTS, "got {lift:02x?}");
        assert_eq!(state(&lift[0]), STOP);
        assert_eq!(lift[0][HEADER_BUTTON], 0);
    });
}

#[test]
fn new_host_session_starts_the_held_contact_again() {
    let rig = Rig::new();
    rig.run(None, async {
        rig.feed(&rig.touch(0, true, false)).await;
        assert_eq!(state(&rig.host.take()[0]), START);
        rig.usb().reset();
        rig.usb().configured(true);
        rig.feed(&rig.touch(1, true, false)).await;
        let reports = rig.host.take();
        assert_eq!(reports.len(), 1, "no lift for a host that saw no contact");
        assert_eq!(state(&reports[0]), START);
    });
}

#[test]
fn only_a_host_without_feature_requests_reboots_as_precision_touchpad() {
    let fallback = Outcome::Reboot(BootRequest {
        variant: Variant::WindowsPtp,
        host: HostOs::Unknown,
    });
    let wait = pass_ms(u64::from(GIVE_UP_AFTER_MS) + TICK_MS);
    assert_eq!(Rig::new().run(Some(GIVE_UP_AFTER_MS), wait), Some(fallback));

    let rig = Rig::new();
    let outcome = rig.run(Some(GIVE_UP_AFTER_MS), async {
        pass_ms(u64::from(GIVE_UP_AFTER_MS) - TICK_MS).await;
        let mut buf = [0; SURFACE_REPORT_LEN];
        let id = ReportId::Feature(SURFACE_REPORT);
        let len = rig.requests().get_report(id, &mut buf);
        assert_eq!(len, Some(SURFACE_REPORT_LEN));
        pass_ms(2 * TICK_MS).await;
        assert_eq!(rig.device.host(), HostOs::MacOs);
    });
    assert_eq!(outcome, None);
}

#[test]
fn feature_write_counts_as_the_handshake_and_other_reports_are_ignored() {
    let rig = Rig::new();
    let outcome = rig.run(Some(GIVE_UP_AFTER_MS), async {
        let mut requests = rig.requests();
        let mut buf = [0; SURFACE_REPORT_LEN];
        let input = ReportId::In(MULTITOUCH_REPORT);
        assert_eq!(requests.get_report(input, &mut buf), None);
        let response = requests.set_report(ReportId::Out(MULTITOUCH_REPORT), &[]);
        assert!(matches!(response, OutResponse::Accepted));
        pass_ms(2 * TICK_MS).await;
        assert_eq!(rig.device.host(), HostOs::Unknown);

        let mode = ReportId::Feature(MULTITOUCH_REPORT);
        requests.set_report(mode, &[MULTITOUCH_REPORT, 1]);
        pass_ms(u64::from(GIVE_UP_AFTER_MS)).await;
        assert_eq!(rig.device.host(), HostOs::MacOs);
    });
    assert_eq!(outcome, None);
}

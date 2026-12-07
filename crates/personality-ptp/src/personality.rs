//! The run loop: forwards the pad's reports or turns them into gestures.

use bridge_core::boot::BootRequest;
use bridge_core::keys::Profile;
use bridge_core::{HostOs, Outcome, ReportSink, Variant};
use embassy_futures::select::{Either, select};
use embassy_time::{Duration, Instant, Ticker, with_timeout};
use embassy_usb::Builder;
use embassy_usb::class::hid::{self, HidWriter};
use embassy_usb::driver::Driver;
use gestures::{CornerHold, Engine, EscapeHatch};
use pad_service::RawReport;
use touch::{FrameAssembler, PalmGuard};
use usb_support::{
    Bridge, MouseKeyboard, MouseKeyboardSink, UsbSink, hid_config, mouse_keyboard_sink,
};

use crate::lifts::ContactTracker;
use crate::{Observations, Options, Requests};

const TICK_MS: u64 = 4;
/// Gives up on a host that polls the touchpad interface no more.
const WRITE_TIMEOUT_MS: u64 = 50;
/// Fits the longest report the pad service forwards.
const TOUCHPAD_PACKET_LEN: usize = 64;
const FALLBACK_WIDTH_MM: f32 = 100.0;
const FALLBACK_HEIGHT_MM: f32 = 60.0;

/// Holds the memory the USB interfaces borrow for the device's lifetime.
pub struct Resources<'d> {
    touchpad_state: hid::State<'d>,
    mouse_keyboard_state: hid::State<'d>,
    requests: Option<Requests<'d>>,
    observations: Observations,
}

impl Default for Resources<'_> {
    fn default() -> Self {
        Self {
            touchpad_state: hid::State::new(),
            mouse_keyboard_state: hid::State::new(),
            requests: None,
            observations: Observations::new(),
        }
    }
}

type UsbTouchpadSink<'d, D> = UsbSink<'d, D, TOUCHPAD_PACKET_LEN>;
type UsbPtpPersonality<'d, D> =
    PtpPersonality<'d, UsbTouchpadSink<'d, D>, MouseKeyboardSink<'d, D>>;

pub struct PtpPersonality<'d, P: ReportSink, M: ReportSink> {
    touchpad: P,
    mouse_keyboard: MouseKeyboard<M>,
    bridge: Bridge<'d>,
    observations: &'d Observations,
    options: Options,
    assembler: Option<FrameAssembler>,
    engine: Engine,
    tracker: Option<ContactTracker>,
    palm_guard: PalmGuard,
    corners: Option<CornerHold>,
    escape: EscapeHatch,
    session: u32,
    suspend_count: u32,
    /// Holds the mode for one loop pass: the host drives the touchpad.
    passthrough: bool,
    /// Stays set until the host has the lifts it may lack.
    lifts_pending: bool,
}

impl<'d, D: Driver<'d>> UsbPtpPersonality<'d, D> {
    /// Adds the touchpad interface, then the mouse and keyboard interface, to `builder`.
    pub fn usb(
        builder: &mut Builder<'d, D>,
        resources: &'d mut Resources<'d>,
        bridge: Bridge<'d>,
        options: Options,
    ) -> Self {
        let observations: &'d Observations = &resources.observations;
        let requests = Requests::new(bridge.link, bridge.pad, observations);
        let config = hid_config(
            &bridge.pad.report_descriptor,
            Some(resources.requests.insert(requests)),
            TOUCHPAD_PACKET_LEN as u16,
        );
        let touchpad = UsbSink(HidWriter::new(
            builder,
            &mut resources.touchpad_state,
            config,
        ));
        let mouse_keyboard = mouse_keyboard_sink(builder, &mut resources.mouse_keyboard_state);
        Self::new(touchpad, mouse_keyboard, bridge, observations, options)
    }
}

impl<'d, P: ReportSink, M: ReportSink> PtpPersonality<'d, P, M> {
    /// `observations` must be the ones the transport's [`Requests`] record into.
    pub fn new(
        touchpad: P,
        mouse_keyboard: M,
        bridge: Bridge<'d>,
        observations: &'d Observations,
        options: Options,
    ) -> Self {
        let Bridge { pad, device, .. } = bridge;
        let assembler = FrameAssembler::new(pad.layout.clone(), pad.extras, FALLBACK_WIDTH_MM);
        let geometry = assembler.as_ref().map(FrameAssembler::geometry);
        let (width_mm, height_mm) = geometry
            .map_or((FALLBACK_WIDTH_MM, FALLBACK_HEIGHT_MM), |geometry| {
                (geometry.width_mm, geometry.height_mm)
            });
        let profile = options.host.key_profile();
        Self {
            touchpad,
            mouse_keyboard: MouseKeyboard::new(mouse_keyboard, profile),
            bridge,
            observations,
            assembler,
            engine: Engine::new(gesture_config(profile), width_mm, height_mm),
            tracker: ContactTracker::new(&pad.layout),
            palm_guard: PalmGuard::default(),
            corners: options
                .pairing_gesture
                .then(|| CornerHold::new(width_mm, height_mm)),
            escape: EscapeHatch::default(),
            session: device.host_session(),
            suspend_count: device.suspend_count(),
            passthrough: false,
            lifts_pending: false,
            options,
        }
    }

    /// Runs until the device must reboot or pair.
    pub async fn run(mut self) -> Outcome {
        let mut ticker = Ticker::every(Duration::from_millis(TICK_MS));
        loop {
            self.follow_host();
            self.send_pending_lifts().await;
            let reports = &self.bridge.link.reports;
            let outcome = match select(reports.receive(), ticker.next()).await {
                Either::First(report) => self.handle_report(report).await,
                Either::Second(()) => self.handle_tick(),
            };
            if let Some(outcome) = outcome {
                return outcome;
            }
            self.send_gestures().await;
        }
    }

    /// Forgets the previous host after a new session, then updates the mode.
    fn follow_host(&mut self) {
        let session = self.bridge.device.host_session();
        if session != self.session {
            self.session = session;
            log::info!("ptp: new host session, resetting host state");
            self.observations.reset();
            self.bridge.link.reset_host_state();
            if let Some(tracker) = &mut self.tracker {
                tracker.reset();
            }
        }
        let passthrough = self.observations.host_drives_touchpad();
        if passthrough != self.passthrough {
            self.passthrough = passthrough;
            let mode = match passthrough {
                true => "passthrough (host drives the touchpad)",
                false => "gesture fallback",
            };
            log::info!("ptp: {mode}");
            self.engine.reset();
        }
    }

    /// Lifts the host's contacts after a resume or a lost report.
    async fn send_pending_lifts(&mut self) {
        let device = self.bridge.device;
        let suspend_count = device.suspend_count();
        let is_resumed = !device.is_suspended() && suspend_count != self.suspend_count;
        if is_resumed {
            self.suspend_count = suspend_count;
        }
        self.lifts_pending |= is_resumed || self.bridge.link.take_dropped();
        if self.lifts_pending && !device.is_suspended() {
            self.lifts_pending = self.passthrough && !self.send_lifts().await;
        }
    }

    /// Returns false while the host still misses a lift.
    async fn send_lifts(&mut self) -> bool {
        let lifts = self.tracker.as_ref().map(ContactTracker::lifts);
        let Some(lifts) = lifts.filter(|lifts| !lifts.is_empty()) else {
            return true;
        };
        for report in &lifts {
            if !self.send_touchpad(report).await {
                return false;
            }
        }
        log::info!("ptp: released {} stuck contact report(s)", lifts.len());
        if let Some(tracker) = &mut self.tracker {
            tracker.lifts_delivered();
        }
        true
    }

    /// Returns false if the host did not take the report in time.
    async fn send_touchpad(&mut self, report: &[u8]) -> bool {
        let timeout = Duration::from_millis(WRITE_TIMEOUT_MS);
        let sent = with_timeout(timeout, self.touchpad.send(report)).await;
        sent.unwrap_or(false)
    }

    async fn handle_report(&mut self, mut report: RawReport) -> Option<Outcome> {
        let now_us = Instant::now().as_micros();
        let Bridge { link, device, .. } = self.bridge;
        if device.is_suspended() {
            device.request_wake();
            return None;
        }
        if self.passthrough {
            self.forward(&mut report).await;
        }
        let mut frame = self.assembler.as_mut()?.push(&report)?;
        if let Some(corners) = &mut self.corners
            && corners.update(&frame, now_us)
        {
            return Some(Outcome::Pair);
        }
        if self.passthrough {
            return None;
        }
        self.palm_guard.apply(&mut frame, link.palm_detected());
        if self.escape.update(&frame, now_us) {
            return Some(Outcome::Bootloader);
        }
        self.engine.frame(&frame, now_us);
        None
    }

    async fn forward(&mut self, report: &mut RawReport) {
        if let Some(tracker) = &mut self.tracker {
            tracker.guard(report, self.bridge.link.palm_detected());
        }
        if !self.send_touchpad(report).await {
            self.lifts_pending = true;
        } else if let Some(tracker) = &mut self.tracker {
            tracker.observe(report);
        }
    }

    fn handle_tick(&mut self) -> Option<Outcome> {
        if !self.passthrough {
            self.engine.tick(Instant::now().as_micros());
        }
        self.identify_host()
    }

    /// Detects a host that drives the touchpad, and a silent Mac.
    fn identify_host(&mut self) -> Option<Outcome> {
        let device = self.bridge.device;
        let drives_touchpad = self.observations.host_drives_touchpad();
        if drives_touchpad {
            device.set_host(HostOs::Windows);
        }
        let host = match self.options.host {
            HostOs::Unknown if drives_touchpad => HostOs::Windows,
            learned => learned,
        };
        self.apply_profile(host.key_profile());
        let after_ms = self.options.detect_mac_after_ms?;
        let is_silent = !self.observations.host_uses_features();
        if is_silent && device.configured_for_ms()? >= after_ms {
            log::info!("ptp: no feature request {after_ms} ms after configuration: assuming macOS");
            return Some(Outcome::Reboot(BootRequest {
                variant: Variant::MacTrackpad,
                host: HostOs::MacOs,
            }));
        }
        None
    }

    fn apply_profile(&mut self, profile: Profile) {
        if self.mouse_keyboard.profile() != profile {
            self.mouse_keyboard.set_profile(profile);
            self.engine.set_config(gesture_config(profile));
        }
    }

    async fn send_gestures(&mut self) {
        // keep the reports queued while suspended (a blocked write stops wake requests)
        if self.bridge.device.is_suspended() {
            return;
        }
        while let Some(output) = self.engine.poll() {
            self.mouse_keyboard.send(output).await;
        }
    }
}

/// Windows scrolls the content with the fingers and accelerates the pointer itself.
fn gesture_config(profile: Profile) -> gestures::Config {
    match profile {
        Profile::Mac => gestures::Config::default(),
        Profile::Windows => gestures::Config {
            acceleration: false,
            scroll_invert_x: true,
            scroll_invert_y: true,
        },
    }
}

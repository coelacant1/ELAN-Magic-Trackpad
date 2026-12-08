//! The run loop: encodes the pad's frames and keeps the host's contacts in step.
//!
//! macOS has no timeout for a contact or a button that stops being reported. After the
//! host missed a report (a write that timed out, a suspend, a full queue) the personality
//! sends the reports that lift what the host still holds.

use bridge_core::boot::BootRequest;
use bridge_core::{HostOs, Outcome, ReportSink, Variant};
use embassy_futures::select::{Either, select};
use embassy_time::{Duration, Instant, Ticker, with_timeout};
use embassy_usb::Builder;
use embassy_usb::class::hid::{self, HidWriter, RequestHandler};
use embassy_usb::driver::Driver;
use gestures::{CornerHold, EscapeHatch};
use pad_service::{PadInfo, RawReport};
use touch::{Frame, FrameAssembler, PalmGuard};
use usb_support::{Bridge, UsbSink, hid_config};

use crate::descriptors::{
    ACTUATOR_REPORT_DESCRIPTOR, DEVICE_MANAGEMENT_REPORT_DESCRIPTOR, MULTITOUCH_REPORT_DESCRIPTOR,
};
use crate::features::Surface;
use crate::report::MAX_REPORT_LEN;
use crate::requests::{ActuatorRequests, DeviceManagementRequests};
use crate::{Encoder, Handshake, Options, Requests};

const TICK_MS: u64 = 8;
/// Gives up on a host that polls the multitouch interface no more.
const WRITE_TIMEOUT_MS: u64 = 50;
const IDLE_WRITE_TIMEOUT_MS: u64 = 20;
const MULTITOUCH_PACKET_LEN: u16 = 64;
const DEVICE_MANAGEMENT_PACKET_LEN: u16 = 8;
const ACTUATOR_PACKET_LEN: u16 = 16;
/// Polls the interfaces that send no input reports.
const SILENT_POLL_MS: u8 = 10;
/// Sizes the report buffer of a writer that sends nothing.
const NO_REPORT_LEN: usize = 0;
const FALLBACK_WIDTH_MM: f32 = 100.0;
const FALLBACK_SIZE_MM: (f32, f32) = (150.0, 90.0);

/// Holds the memory the USB interfaces borrow for the device's lifetime.
pub struct Resources<'d> {
    device_management_state: hid::State<'d>,
    multitouch_state: hid::State<'d>,
    actuator_state: hid::State<'d>,
    handshake: Handshake,
    requests: Option<Requests<'d>>,
    device_management_requests: DeviceManagementRequests,
    actuator_requests: ActuatorRequests,
}

impl Default for Resources<'_> {
    fn default() -> Self {
        Self {
            device_management_state: hid::State::new(),
            multitouch_state: hid::State::new(),
            actuator_state: hid::State::new(),
            handshake: Handshake::new(),
            requests: None,
            device_management_requests: DeviceManagementRequests,
            actuator_requests: ActuatorRequests,
        }
    }
}

type UsbMagicTrackpad<'d, D> = MagicTrackpad<'d, UsbSink<'d, D, MAX_REPORT_LEN>>;

pub struct MagicTrackpad<'d, S: ReportSink> {
    multitouch: S,
    bridge: Bridge<'d>,
    handshake: &'d Handshake,
    options: Options,
    assembler: Option<FrameAssembler>,
    encoder: Encoder,
    palm_guard: PalmGuard,
    corners: Option<CornerHold>,
    escape: EscapeHatch,
    session: u32,
    suspend_count: u32,
    /// Stays set until the host has the lifts it may lack.
    lifts_pending: bool,
}

impl<'d, D: Driver<'d>> UsbMagicTrackpad<'d, D> {
    /// Adds the device management, multitouch and actuator interfaces to `builder`.
    pub fn usb(
        builder: &mut Builder<'d, D>,
        resources: &'d mut Resources<'d>,
        bridge: Bridge<'d>,
        options: Options,
    ) -> Self {
        let handshake: &'d Handshake = &resources.handshake;
        add_silent_interface(
            builder,
            &mut resources.device_management_state,
            silent_hid_config(
                DEVICE_MANAGEMENT_REPORT_DESCRIPTOR,
                &mut resources.device_management_requests,
                DEVICE_MANAGEMENT_PACKET_LEN,
            ),
        );
        let requests = Requests::new(surface(bridge.pad), handshake);
        let config = hid_config(
            MULTITOUCH_REPORT_DESCRIPTOR,
            Some(resources.requests.insert(requests)),
            MULTITOUCH_PACKET_LEN,
        );
        let multitouch = UsbSink(HidWriter::new(
            builder,
            &mut resources.multitouch_state,
            config,
        ));
        add_silent_interface(
            builder,
            &mut resources.actuator_state,
            silent_hid_config(
                ACTUATOR_REPORT_DESCRIPTOR,
                &mut resources.actuator_requests,
                ACTUATOR_PACKET_LEN,
            ),
        );
        Self::new(multitouch, bridge, handshake, options)
    }
}

fn silent_hid_config<'d>(
    report_descriptor: &'d [u8],
    request_handler: &'d mut dyn RequestHandler,
    max_packet_size: u16,
) -> hid::Config<'d> {
    hid::Config {
        poll_ms: SILENT_POLL_MS,
        ..hid_config(report_descriptor, Some(request_handler), max_packet_size)
    }
}

/// Adds an interface whose input endpoint never sends a report.
fn add_silent_interface<'d, D: Driver<'d>>(
    builder: &mut Builder<'d, D>,
    state: &'d mut hid::State<'d>,
    config: hid::Config<'d>,
) {
    HidWriter::<_, NO_REPORT_LEN>::new(builder, state, config);
}

/// Returns the pad's size for the surface feature report.
pub fn surface(pad: &PadInfo) -> Surface {
    let (width_mm, height_mm) = size_mm(assembler(pad).as_ref());
    Surface::from_mm(width_mm, height_mm)
}

fn assembler(pad: &PadInfo) -> Option<FrameAssembler> {
    FrameAssembler::new(pad.layout.clone(), pad.extras, FALLBACK_WIDTH_MM)
}

fn size_mm(assembler: Option<&FrameAssembler>) -> (f32, f32) {
    let geometry = assembler.map(FrameAssembler::geometry);
    geometry.map_or(FALLBACK_SIZE_MM, |geometry| {
        (geometry.width_mm, geometry.height_mm)
    })
}

fn now_ms() -> u32 {
    Instant::now().as_millis() as u32
}

impl<'d, S: ReportSink> MagicTrackpad<'d, S> {
    /// `handshake` must be the one the transport's [`Requests`] record into.
    pub fn new(
        multitouch: S,
        bridge: Bridge<'d>,
        handshake: &'d Handshake,
        options: Options,
    ) -> Self {
        let assembler = assembler(bridge.pad);
        let (width_mm, height_mm) = size_mm(assembler.as_ref());
        let corners = options.pairing_gesture;
        Self {
            multitouch,
            bridge,
            handshake,
            options,
            assembler,
            encoder: Encoder::new(width_mm, height_mm),
            palm_guard: PalmGuard::default(),
            corners: corners.then(|| CornerHold::new(width_mm, height_mm)),
            escape: EscapeHatch::default(),
            session: bridge.device.host_session(),
            suspend_count: bridge.device.suspend_count(),
            lifts_pending: false,
        }
    }

    /// Runs until the device must reboot or pair.
    pub async fn run(mut self) -> Outcome {
        let mut ticker = Ticker::every(Duration::from_millis(TICK_MS));
        loop {
            let reports = &self.bridge.link.reports;
            let event = select(reports.receive(), ticker.next()).await;
            self.follow_host();
            self.send_pending_lifts().await;
            let outcome = match event {
                Either::First(report) => self.handle_report(&report).await,
                Either::Second(()) => self.handle_tick().await,
            };
            if let Some(outcome) = outcome {
                return outcome;
            }
        }
    }

    /// Notes a resume or a lost pad report; forgets a previous host.
    fn follow_host(&mut self) {
        let device = self.bridge.device;
        let suspend_count = device.suspend_count();
        let is_resumed = !device.is_suspended() && suspend_count != self.suspend_count;
        if is_resumed {
            self.suspend_count = suspend_count;
        }
        self.lifts_pending |= is_resumed || self.bridge.link.take_dropped();
        let session = device.host_session();
        if session != self.session {
            self.session = session;
            log::info!("mt2: new host session, forgetting the contacts");
            self.encoder.reset();
            self.lifts_pending = false;
        }
    }

    fn host_listens(&self) -> bool {
        let device = self.bridge.device;
        device.is_configured() && !device.is_suspended()
    }

    /// Lifts the host's contacts and button after it missed a report.
    async fn send_pending_lifts(&mut self) {
        if !self.lifts_pending || !self.host_listens() {
            return;
        }
        self.lifts_pending = false;
        let sent = self.send_frame(&Frame::default()).await;
        if sent > 0 && !self.lifts_pending {
            log::info!("mt2: released the host's contacts with {sent} report(s)");
        }
    }

    /// Returns the number of reports sent; a missed one leaves lifts pending.
    async fn send_frame(&mut self, frame: &Frame) -> usize {
        let delivered = self.encoder.clone();
        let reports = self.encoder.encode(frame, now_ms());
        for (sent, report) in reports.iter().enumerate() {
            if !self.send(report, WRITE_TIMEOUT_MS).await {
                self.encoder.rewind(&delivered);
                self.lifts_pending = true;
                return sent;
            }
        }
        reports.len()
    }

    /// Returns false if the host did not take the report in time.
    async fn send(&mut self, report: &[u8], timeout_ms: u64) -> bool {
        let timeout = Duration::from_millis(timeout_ms);
        let sent = with_timeout(timeout, self.multitouch.send(report)).await;
        sent.unwrap_or(false)
    }

    async fn handle_report(&mut self, report: &RawReport) -> Option<Outcome> {
        let mut frame = self.assembler.as_mut()?.push(report)?;
        let now_us = Instant::now().as_micros();
        if self.escape.update(&frame, now_us) {
            return Some(Outcome::Bootloader);
        }
        if let Some(corners) = &mut self.corners
            && corners.update(&frame, now_us)
        {
            return Some(Outcome::Pair);
        }
        let Bridge { link, device, .. } = self.bridge;
        let is_touched = frame.button || !frame.contacts.is_empty();
        if device.is_suspended() && is_touched {
            device.request_wake();
        }
        if self.host_listens() {
            self.palm_guard.apply(&mut frame, link.palm_detected());
            self.send_frame(&frame).await;
        }
        None
    }

    async fn handle_tick(&mut self) -> Option<Outcome> {
        if self.host_listens()
            && let Some(report) = self.encoder.idle_report(now_ms())
        {
            // skip an idle report the host does not take (no contact changes)
            let _ = self.send(&report, IDLE_WRITE_TIMEOUT_MS).await;
        }
        let device = self.bridge.device;
        if self.handshake.has_started() {
            device.set_host(HostOs::MacOs);
            return None;
        }
        let give_up_after_ms = self.options.give_up_after_ms?;
        if device.configured_for_ms()? >= give_up_after_ms {
            log::warn!("mt2: no feature request {give_up_after_ms} ms after configuration");
            return Some(Outcome::Reboot(BootRequest {
                variant: Variant::WindowsPtp,
                host: HostOs::Unknown,
            }));
        }
        None
    }
}

//! What the pad task shares with the personality and the console.

use core::cell::RefCell;
use core::sync::atomic::{AtomicBool, Ordering};

use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::{Channel, TrySendError};
use embedded_hal_async::delay::DelayNs;
use hid_descriptor::PtpLayout;
use touch::synthetic::{FRAME_INTERVAL_MS, Gesture};

use crate::config::{ConfigReport, ConfigWrites, Features};
use crate::{PadCommand, PadInfo, RawReport, diag, log_hex};

const REPORT_QUEUE_LEN: usize = 16;
const COMMAND_QUEUE_LEN: usize = 8;
const INJECT_COMMAND: &str = "inject ";

pub struct Link {
    pub reports: Channel<CriticalSectionRawMutex, RawReport, REPORT_QUEUE_LEN>,
    pub commands: Channel<CriticalSectionRawMutex, PadCommand, COMMAND_QUEUE_LEN>,
    features: Mutex<CriticalSectionRawMutex, RefCell<Features>>,
    dropped: AtomicBool,
    raw_dump: AtomicBool,
    palm: AtomicBool,
}

impl Link {
    pub const fn new() -> Self {
        Self {
            reports: Channel::new(),
            commands: Channel::new(),
            features: Mutex::new(RefCell::new(Features::new())),
            dropped: AtomicBool::new(false),
            raw_dump: AtomicBool::new(false),
            palm: AtomicBool::new(false),
        }
    }

    fn with_features<T>(&self, action: impl FnOnce(&mut Features) -> T) -> T {
        self.features
            .lock(|features| action(&mut features.borrow_mut()))
    }

    pub(crate) fn configure(&self, layout: &PtpLayout) {
        self.with_features(|features| features.configure(layout));
    }

    /// Returns false when the cache is full.
    pub(crate) fn cache_feature(&self, id: u8, data: &[u8]) -> bool {
        self.with_features(|features| features.set(id, data))
    }

    /// Copies a cached feature report, without ID, and returns its length.
    pub fn read_feature(&self, id: u8, buf: &mut [u8]) -> Option<usize> {
        self.with_features(|features| {
            let data = features.get(id)?;
            let len = data.len().min(buf.len());
            buf[..len].copy_from_slice(&data[..len]);
            Some(len)
        })
    }

    /// Returns false for anything but a configuration report; stall those requests.
    pub fn write_feature(&self, id: u8, data: &[u8]) -> bool {
        let Some(payload) = self.with_features(|features| features.host_write(id, data)) else {
            let len = data.len();
            log::warn!("pad: refusing host write to feature {id} ({len} bytes)");
            return false;
        };
        self.queue(id, payload);
        true
    }

    /// Reports a palm from an ELAN register because pad reports omit palms.
    pub fn palm_detected(&self) -> bool {
        self.palm.load(Ordering::Relaxed)
    }

    pub(crate) fn set_palm_detected(&self, detected: bool) {
        self.palm.store(detected, Ordering::Relaxed);
    }

    /// Returns false if the pad has no latency mode.
    ///
    /// In high latency the pad scans less often and still wakes on touch.
    pub(crate) fn set_latency_mode(&self, high: bool) -> bool {
        let write = self.with_features(|features| features.latency_write(high));
        write.map(|(id, payload)| self.queue(id, payload)).is_some()
    }

    /// Restores what a new host expects; call on USB reset or deconfiguration.
    pub fn reset_host_state(&self) {
        let writes = self.with_features(Features::host_reset_writes);
        for (id, payload) in writes {
            self.queue(id, payload);
        }
    }

    pub(crate) fn restore_writes(&self) -> ConfigWrites {
        self.with_features(Features::restore_writes)
    }

    /// Returns whether a full queue dropped a report since the last call.
    pub fn take_dropped(&self) -> bool {
        // load then store because thumbv6m has no atomic swap
        let dropped = self.dropped.load(Ordering::Acquire);
        if dropped {
            self.dropped.store(false, Ordering::Release);
        }
        dropped
    }

    pub(crate) fn set_raw_dump(&self, on: bool) {
        self.raw_dump.store(on, Ordering::Relaxed);
    }

    fn queue(&self, id: u8, payload: ConfigReport) {
        let command = PadCommand::WriteConfig { id, payload };
        if self.commands.try_send(command).is_err() {
            log::warn!("pad: command queue full, dropped feature {id}");
        }
    }

    /// Feeds a synthetic gesture to the personality at the pad's frame rate.
    ///
    /// The pad's own reports keep coming, so nothing may touch the pad meanwhile.
    pub async fn inject(&self, pad: &PadInfo, gesture: &Gesture, delay: &mut impl DelayNs) {
        log::info!("inject: {gesture}");
        for n in 0..gesture.frame_count() {
            gesture.frame(&pad.layout, &pad.extras, n, |report| {
                // skip a report too long to queue (as with the pad's own)
                let _ = self.push_report(report);
            });
            delay.delay_ms(FRAME_INTERVAL_MS).await;
        }
        log::info!("inject: done");
    }

    /// Runs `inject` or a diagnostic command typed on the console.
    ///
    /// Logs the help, with `board_help` after it, for any other line. `pad` is the pad once
    /// it's initialized. `inject <fingers> [hold|swipe] [ms]` sends synthetic touches.
    pub async fn console_line(
        &self,
        pad: Option<&PadInfo>,
        line: &str,
        delay: &mut impl DelayNs,
        board_help: &str,
    ) {
        if let Some(args) = line.trim().strip_prefix(INJECT_COMMAND) {
            let Some(pad) = pad else {
                return log::warn!("inject: no touchpad yet");
            };
            match Gesture::parse(args, touch::MAX_FINGERS) {
                Some(gesture) => self.inject(pad, &gesture, delay).await,
                None => log::warn!(
                    "inject: expected <fingers 1-{}> [hold|swipe] [ms]",
                    touch::MAX_FINGERS
                ),
            }
            return;
        }
        match diag::parse(line) {
            Some(command) if pad.is_some() => self.commands.send(PadCommand::Diag(command)).await,
            Some(_) => log::warn!("no touchpad connected yet"),
            None => log::info!(
                "{} | {INJECT_COMMAND}<fingers> [hold|swipe] [ms]{board_help}",
                diag::HELP
            ),
        }
    }

    /// Queues one of the pad's input reports, after logging it if the raw dump is on.
    ///
    /// Returns false for a report too long to queue.
    pub(crate) fn forward(&self, report: &[u8]) -> bool {
        if self.raw_dump.load(Ordering::Relaxed) {
            log_hex("raw", report);
        }
        self.push_report(report)
    }

    /// Drops the oldest report, and flags it, when the consumer is behind.
    fn push_report(&self, report: &[u8]) -> bool {
        let Ok(report) = RawReport::from_slice(report) else {
            return false;
        };
        if let Err(TrySendError::Full(report)) = self.reports.try_send(report) {
            self.dropped.store(true, Ordering::Release);
            // make room, unless the consumer just did
            let _ = self.reports.try_receive();
            // drop the report if another producer took the room
            let _ = self.reports.try_send(report);
        }
        true
    }
}

impl Default for Link {
    fn default() -> Self {
        Self::new()
    }
}

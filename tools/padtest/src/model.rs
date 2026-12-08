//! Statistics and the current touches, built from the console and macOS events.

mod summary;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use touch::Frame;

pub use summary::Check;

use crate::events::{Event, MacDevice, MacFinger, MacFrame};
use crate::macos::OUR_FAMILY;
use crate::report::{ConsoleItem, ConsoleParser, Decoder};

const LOG_LINES: usize = 300;
const MAX_COUNTED_CONTACTS: usize = 5;
/// Gaps longer than this are pauses between touches, not scan intervals.
const MAX_SCAN_INTERVAL_MS: f64 = 100.0;
const SCAN_INTERVAL_SMOOTHING: f64 = 0.05;
const SCAN_TIME_UNITS_PER_MS: f64 = 10.0;
const CURSOR_MOVED_THRESHOLD: f64 = 3.0;
/// Drops contacts once reports stop (the lift may be lost).
const STALE_AFTER: Duration = Duration::from_millis(250);
const RATE_WINDOW: Duration = Duration::from_secs(1);
/// Bounds the timestamps of one rate, far above any report rate.
const MAX_RATE_SAMPLES: usize = 4096;

/// Counts the events of the last second.
#[derive(Debug, Default)]
pub struct RateMeter {
    times: VecDeque<Instant>,
    pub peak_hz: f64,
}

impl RateMeter {
    fn hit(&mut self, now: Instant) {
        self.times.push_back(now);
        let old = |t: &Instant| now.duration_since(*t) > RATE_WINDOW;
        while self.times.front().is_some_and(old) || self.times.len() > MAX_RATE_SAMPLES {
            self.times.pop_front();
        }
        self.peak_hz = self.peak_hz.max(self.hz(now));
    }

    pub fn hz(&self, now: Instant) -> f64 {
        let recent = |t: &&Instant| now.saturating_duration_since(**t) <= RATE_WINDOW;
        self.times.iter().filter(recent).count() as f64 / RATE_WINDOW.as_secs_f64()
    }
}

/// Holds a contact's last measurement (only a frame's first contact carries one).
#[derive(Debug, Clone, Copy, Default)]
pub struct Track {
    pub pressure: Option<u8>,
    pub size: Option<(u8, u8)>,
}

/// What the pad's reports have shown so far.
#[derive(Default)]
pub struct Pad {
    parser: ConsoleParser,
    pub decoder: Decoder,
    pub frame: Frame,
    last_frame_at: Option<Instant>,
    pub tracks: BTreeMap<u8, Track>,
    pub reports_total: u64,
    pub reports_by_id: BTreeMap<u8, u64>,
    pub frames_total: u64,
    pub report_rate: RateMeter,
    pub frame_rate: RateMeter,
    last_scan: Option<u16>,
    pub scan_interval_ms: Option<f64>,
    pub scan_interval_avg_ms: Option<f64>,
    pub max_contacts: usize,
    /// Marks index n once n contacts touch; the last counts more.
    counts_seen: [bool; MAX_COUNTED_CONTACTS + 1],
    pub clicks: u64,
    pub pressure_range: Option<(u8, u8)>,
    pub max_size: Option<(u8, u8)>,
    palm_seen: bool,
}

/// What macOS has decoded so far.
#[derive(Default)]
pub struct Mac {
    pub supported: bool,
    pub devices: Vec<MacDevice>,
    pub fingers: Vec<MacFinger>,
    pub frames_total: u64,
    pub rate: RateMeter,
    last_frame_at: Option<Instant>,
    pub last_frame_no: i32,
    pub max_contacts: usize,
    pub compared: u64,
    pub matched: u64,
    pub cursor: Option<(f64, f64)>,
    cursor_origin: Option<(f64, f64)>,
    cursor_moved: bool,
}

#[derive(Default)]
pub struct Model {
    pub paused: bool,
    pub rec_status: Option<String>,
    pub rec_last_file: Option<String>,
    pub port: Option<String>,
    pub serial_status: String,
    pub log: VecDeque<String>,
    pub log_total: u64,
    pub pad: Pad,
    pub mac: Mac,
}

impl Model {
    pub fn new(mac_supported: bool) -> Self {
        Self {
            serial_status: "looking for the bridge serial port...".into(),
            mac: Mac {
                supported: mac_supported,
                ..Mac::default()
            },
            ..Self::default()
        }
    }

    /// Clears the statistics and checklist; keeps the connection and the log.
    pub fn reset(&mut self) {
        self.pad = Pad::default();
        self.mac = Mac {
            supported: self.mac.supported,
            devices: std::mem::take(&mut self.mac.devices),
            cursor: self.mac.cursor,
            cursor_origin: self.mac.cursor,
            ..Mac::default()
        };
    }

    pub fn handle(&mut self, event: Event, now: Instant) {
        match event {
            Event::SerialOpen(name) => {
                self.serial_status = format!("connected to {name}, raw dump on");
                self.port = Some(name);
            }
            Event::SerialStatus(status) => {
                self.serial_status = status;
                self.port = None;
            }
            Event::Line(line) if !self.paused => {
                for item in self.pad.parser.push_line(&line) {
                    self.console_item(item, now);
                }
            }
            Event::MacDevices(devices) => self.mac.devices = devices,
            Event::MacFrame(frame) if !self.paused && frame.family == OUR_FAMILY => {
                self.mac_frame(frame, now);
            }
            Event::Line(_) | Event::MacFrame(_) => {}
        }
    }

    fn console_item(&mut self, item: ConsoleItem, now: Instant) {
        match item {
            ConsoleItem::Log(line) => {
                self.log_total += 1;
                self.log.push_back(line);
                while self.log.len() > LOG_LINES {
                    self.log.pop_front();
                }
            }
            ConsoleItem::Report(report) => self.pad.report(&report, now),
        }
    }

    fn mac_frame(&mut self, frame: MacFrame, now: Instant) {
        let mac = &mut self.mac;
        mac.frames_total += 1;
        mac.rate.hit(now);
        mac.last_frame_at = Some(now);
        mac.last_frame_no = frame.frame;
        mac.fingers = frame.fingers;
        let mac_count = mac.touch_count();
        mac.max_contacts = mac.max_contacts.max(mac_count);
        let pad_count = self.pad.touch_count(now);
        if pad_count > 0 {
            mac.compared += 1;
            if mac_count == pad_count || mac_count == self.pad.frame.fingers().count() {
                mac.matched += 1;
            }
        }
    }

    pub fn cursor_sample(&mut self, position: (f64, f64)) {
        let origin = *self.mac.cursor_origin.get_or_insert(position);
        let travel = (position.0 - origin.0).hypot(position.1 - origin.1);
        if travel > CURSOR_MOVED_THRESHOLD && !self.paused {
            self.mac.cursor_moved = true;
        }
        self.mac.cursor = Some(position);
    }
}

impl Pad {
    fn report(&mut self, report: &[u8], now: Instant) {
        self.reports_total += 1;
        let id = report.first().copied().unwrap_or(0);
        *self.reports_by_id.entry(id).or_default() += 1;
        self.report_rate.hit(now);
        if let Some(frame) = self.decoder.push(report) {
            self.frame_done(frame, now);
        }
    }

    fn frame_done(&mut self, frame: Frame, now: Instant) {
        self.frames_total += 1;
        self.frame_rate.hit(now);
        if let Some(scan) = frame.scan_time_100us {
            let delta = self.last_scan.map_or(0, |last| scan.wrapping_sub(last));
            if delta > 0 {
                self.scan_interval(f64::from(delta) / SCAN_TIME_UNITS_PER_MS);
            }
            self.last_scan = Some(scan);
        }
        let count = frame.contacts.len();
        self.max_contacts = self.max_contacts.max(count);
        if count > 0 {
            self.counts_seen[count.min(MAX_COUNTED_CONTACTS)] = true;
        }
        if frame.button && !self.frame.button {
            self.clicks += 1;
        }
        self.measure(&frame);
        self.frame = frame;
        self.last_frame_at = Some(now);
    }

    /// Updates the ranges and each touching contact's last measurement.
    fn measure(&mut self, frame: &Frame) {
        let touching = |id: &u8| frame.contacts.iter().any(|c| c.id == *id);
        self.tracks.retain(|id, _| touching(id));
        for contact in &frame.contacts {
            self.palm_seen |= !contact.confident;
            if let Some(p) = contact.pressure {
                let (low, high) = self.pressure_range.unwrap_or((p, p));
                self.pressure_range = Some((low.min(p), high.max(p)));
            }
            let track = self.tracks.entry(contact.id).or_default();
            if let Some((width, height)) = contact.size {
                let (max_w, max_h) = self.max_size.unwrap_or((width, height));
                self.max_size = Some((max_w.max(width), max_h.max(height)));
                track.pressure = contact.pressure;
                track.size = contact.size;
            }
        }
    }

    fn scan_interval(&mut self, ms: f64) {
        self.scan_interval_ms = Some(ms);
        if ms < MAX_SCAN_INTERVAL_MS {
            let average = self.scan_interval_avg_ms.map_or(ms, |average| {
                average * (1.0 - SCAN_INTERVAL_SMOOTHING) + ms * SCAN_INTERVAL_SMOOTHING
            });
            self.scan_interval_avg_ms = Some(average);
        }
    }

    pub fn stale(&self, now: Instant) -> bool {
        self.last_frame_at
            .is_none_or(|t| now.duration_since(t) > STALE_AFTER)
    }

    pub fn touch_count(&self, now: Instant) -> usize {
        match self.stale(now) {
            true => 0,
            false => self.frame.contacts.len(),
        }
    }
}

impl Mac {
    pub fn fresh(&self, now: Instant) -> bool {
        self.last_frame_at
            .is_some_and(|t| now.duration_since(t) < STALE_AFTER)
    }

    pub fn touch_count(&self) -> usize {
        self.fingers.iter().filter(|f| f.touching()).count()
    }

    pub fn listening(&self) -> bool {
        self.devices.iter().any(|d| d.ours)
    }
}

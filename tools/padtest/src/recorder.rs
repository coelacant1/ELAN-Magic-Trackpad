//! Session log as JSON Lines; `t` = seconds since recording started.

use std::fs::{self, File};
use std::io::{self, BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::events::{Event, MacFrame};
use crate::report::parse_hex_dump;

pub const LOG_DIR: &str = "padtest-logs";
/// Stops a forgotten recording before it fills the disk (hours of touching).
const MAX_LOG_BYTES: u64 = 256 * 1024 * 1024;
const FLUSH_EVERY_EVENTS: u64 = 200;
/// Bounds the file name search within one second.
const MAX_LOGS_PER_SECOND: u32 = 100;

pub const MARKER_KEY_LABELS: [&str; 9] = [
    "builtin: tap-tap-drag",
    "dell: tap-tap-drag",
    "builtin: slow then fast moves",
    "dell: slow then fast moves",
    "builtin: two-finger scroll + flick",
    "dell: two-finger scroll + flick",
    "dell: click-drag",
    "dell: force click",
    "dell: something wrong here",
];

/// The open log and what has gone into it.
struct Log {
    out: BufWriter<File>,
    start: Instant,
    bytes: u64,
    numbered_markers: u32,
    last_cursor: Option<(f64, f64)>,
}

#[derive(Default)]
pub struct Recorder {
    log: Option<Log>,
    path: Option<PathBuf>,
    events: u64,
    last_marker: Option<String>,
    /// Says why a recording ended by itself.
    stopped: Option<String>,
}

/// Creates a time-stamped file without overwriting an earlier one.
fn create_log(dir: &Path, stamp: u64) -> io::Result<(PathBuf, File)> {
    fs::create_dir_all(dir)?;
    for n in 0..MAX_LOGS_PER_SECOND {
        let suffix = if n > 0 {
            format!("-{n}")
        } else {
            String::new()
        };
        let path = dir.join(format!("session-{stamp}{suffix}.jsonl"));
        match File::options().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

impl Recorder {
    pub fn active(&self) -> bool {
        self.log.is_some()
    }

    /// Starts a log in `dir`, or ends the running one.
    pub fn toggle(&mut self, dir: &Path) -> io::Result<()> {
        if self.active() {
            return self.finish();
        }
        let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH);
        // name by 0 if the clock reads before 1970
        let stamp = since_epoch.map_or(0, |d| d.as_secs());
        let (path, file) = create_log(dir, stamp)?;
        let log = Log {
            out: BufWriter::new(file),
            start: Instant::now(),
            bytes: 0,
            numbered_markers: 0,
            last_cursor: None,
        };
        *self = Self {
            log: Some(log),
            path: Some(path),
            ..Self::default()
        };
        self.marker("recording started", Instant::now());
        Ok(())
    }

    /// Ends the running log, if any, and reports a failed last write.
    pub fn finish(&mut self) -> io::Result<()> {
        self.log.take().map_or(Ok(()), |mut log| log.out.flush())
    }

    /// Describes the running recording for the status line.
    pub fn status(&self) -> Option<String> {
        let path = self.path.as_ref().filter(|_| self.active())?;
        let marker = self.last_marker.as_ref();
        let marker = marker.map(|m| format!("  |  last marker: {m}"));
        Some(format!(
            "RECORDING {} ({} events){}",
            path.display(),
            self.events,
            marker.unwrap_or_default()
        ))
    }

    /// Names the latest log, with the reason if it ended by itself.
    pub fn last_file(&self) -> Option<String> {
        let path = self.path.as_ref()?.display();
        Some(match &self.stopped {
            Some(reason) => format!("{path} (stopped: {reason})"),
            None => path.to_string(),
        })
    }

    fn elapsed(&self, now: Instant) -> f64 {
        let start = self.log.as_ref().map(|log| log.start);
        start.map_or(0.0, |start| {
            now.saturating_duration_since(start).as_secs_f64()
        })
    }

    /// Ends the recording on a failed write or at the size limit.
    fn write(&mut self, line: String) {
        let Some(log) = self.log.as_mut() else { return };
        self.events += 1;
        log.bytes += line.len() as u64 + 1;
        let mut result = writeln!(log.out, "{line}");
        if result.is_ok() && self.events.is_multiple_of(FLUSH_EVERY_EVENTS) {
            result = log.out.flush();
        }
        let full = log.bytes >= MAX_LOG_BYTES;
        self.stopped = match result {
            Err(e) => Some(e.to_string()),
            Ok(()) => full.then(|| "size limit".to_string()),
        };
        if self.stopped.is_some() {
            self.log = None;
        }
    }

    pub fn event(&mut self, event: &Event, now: Instant) {
        if !self.active() {
            return;
        }
        let t = self.elapsed(now);
        let line = match event {
            Event::Line(line) => console_json(t, line),
            Event::MacFrame(frame) => mac_json(t, frame),
            Event::SerialOpen(port) => {
                let port = json_str(port);
                format!(r#"{{"t":{t:.4},"src":"serial","open":{port}}}"#)
            }
            Event::SerialStatus(status) => {
                let status = json_str(status);
                format!(r#"{{"t":{t:.4},"src":"serial","status":{status}}}"#)
            }
            Event::MacDevices(devices) => {
                let device = |d: &crate::events::MacDevice| {
                    format!(
                        r#"{{"dev":{},"family":{},"builtin":{},"ours":{}}}"#,
                        d.device_id, d.family, d.built_in, d.ours
                    )
                };
                let list: Vec<String> = devices.iter().map(device).collect();
                let list = list.join(",");
                format!(r#"{{"t":{t:.4},"src":"mac_devices","list":[{list}]}}"#)
            }
        };
        self.write(line);
    }

    /// Records the cursor position when it changes.
    pub fn cursor(&mut self, position: (f64, f64), now: Instant) {
        let t = self.elapsed(now);
        let Some(log) = self.log.as_mut() else { return };
        if log.last_cursor.replace(position) == Some(position) {
            return;
        }
        let (x, y) = position;
        self.write(format!(
            r#"{{"t":{t:.4},"src":"cursor","x":{x:.1},"y":{y:.1}}}"#
        ));
    }

    /// Drops the labeled marker of keys 1-9, or the next numbered one.
    pub fn marker_key(&mut self, key: char, now: Instant) {
        let Some(log) = self.log.as_mut() else { return };
        let labeled = key.to_digit(10).and_then(|d| (d as usize).checked_sub(1));
        let label = match labeled.and_then(|i| MARKER_KEY_LABELS.get(i)) {
            Some(label) => label.to_string(),
            None => {
                log.numbered_markers += 1;
                format!("mark {}", log.numbered_markers)
            }
        };
        self.marker(&label, now);
    }

    fn marker(&mut self, label: &str, now: Instant) {
        let t = self.elapsed(now);
        let json = json_str(label);
        self.write(format!(r#"{{"t":{t:.4},"src":"marker","label":{json}}}"#));
        self.last_marker = Some(format!("{t:.1}s {label}"));
    }
}

/// Records a report dump as hex, other lines as text.
fn console_json(t: f64, line: &str) -> String {
    match (parse_hex_dump(line), line.rsplit_once(": ")) {
        (Some((offset, _)), Some((_, hex))) => {
            let source = if offset == 0 { "raw" } else { "raw_cont" };
            let hex = json_str(hex.trim());
            format!(r#"{{"t":{t:.4},"src":"{source}","hex":{hex}}}"#)
        }
        _ => format!(r#"{{"t":{t:.4},"src":"fw","line":{}}}"#, json_str(line)),
    }
}

fn mac_json(t: f64, frame: &MacFrame) -> String {
    let finger = |g: &crate::events::MacFinger| {
        format!(
            "[{},{},{:.4},{:.4},{:.3},{:.2},{:.2},{:.3}]",
            g.identifier, g.state, g.x, g.y, g.size, g.major, g.minor, g.angle
        )
    };
    let fingers: Vec<String> = frame.fingers.iter().map(finger).collect();
    format!(
        r#"{{"t":{t:.4},"src":"mac","family":{},"dev":{},"ts":{:.4},"frame":{},"f":[{}]}}"#,
        frame.family,
        frame.device_id,
        frame.ts,
        frame.frame,
        fingers.join(",")
    )
}

fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::MacFinger;

    #[test]
    fn escapes_text_and_formats_frames() {
        assert_eq!(json_str("a\"b\\c\n"), r#""a\"b\\c\u000a""#);
        let finger = MacFinger {
            identifier: 1,
            state: 4,
            x: 0.5,
            y: 0.25,
            ..MacFinger::default()
        };
        let frame = MacFrame {
            frame: 7,
            family: 129,
            device_id: 42,
            ts: 1.5,
            fingers: vec![finger],
        };
        let json = mac_json(2.0, &frame);
        let start = r#"{"t":2.0000,"src":"mac","family":129,"dev":42,"ts":1.5000,"frame":7,"#;
        assert!(json.starts_with(start), "{json}");
        assert!(json.contains(r#""f":[[1,4,0.5000,0.2500,"#), "{json}");
    }

    #[test]
    fn a_garbled_dump_line_stays_valid_json() {
        let json = console_json(1.0, "raw +0000: 04 \"},{ 0");
        assert!(
            json.ends_with(r#""src":"fw","line":"raw +0000: 04 \"},{ 0"}"#),
            "{json}"
        );
        let json = console_json(1.0, "[ 1.0 INFO  pad] raw +0032: 04 0a \r");
        assert!(
            json.ends_with(r#""src":"raw_cont","hex":"04 0a"}"#),
            "{json}"
        );
    }

    #[test]
    fn two_logs_in_one_second_both_survive() {
        let dir = std::env::temp_dir().join(format!("padtest-test-{}", std::process::id()));
        let (first, _) = create_log(&dir, 5).unwrap();
        let (second, _) = create_log(&dir, 5).unwrap();
        assert_ne!(first, second);
        let mut recorder = Recorder::default();
        recorder.toggle(&dir).unwrap();
        recorder.marker_key('1', Instant::now());
        recorder.marker_key(' ', Instant::now());
        assert!(recorder.status().unwrap().contains("mark 1"));
        recorder.toggle(&dir).unwrap();
        assert_eq!(recorder.status(), None);
        let text = fs::read_to_string(recorder.last_file().unwrap()).unwrap();
        assert!(text.contains(MARKER_KEY_LABELS[0]));
        fs::remove_dir_all(dir).unwrap();
    }
}

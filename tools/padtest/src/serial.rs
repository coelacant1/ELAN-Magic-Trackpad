//! The bridge's serial console, reopened whenever the bridge reboots.

use std::io::{self, ErrorKind, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use bridge_core::BRIDGE_USB_IDS;
use serialport::{SerialPort, SerialPortInfo, SerialPortType};

use crate::events::Event;

const BAUD: u32 = 115_200;
const READ_TIMEOUT: Duration = Duration::from_millis(50);
const ACK_TIMEOUT: Duration = Duration::from_millis(600);
const RETRY_DELAY: Duration = Duration::from_millis(500);
const OPEN_RETRY_DELAY: Duration = Duration::from_secs(1);
const QUEUE_FULL_DELAY: Duration = Duration::from_millis(5);
pub const READ_BUFFER_LEN: usize = 4096;
const MAX_LINE_LEN: usize = 4096;
const RAW_ON: &[u8] = b"\r\nraw on\r\n";
const RAW_OFF: &[u8] = b"raw off\r\n";
const RAW_OFF_ACK: &[u8] = b"raw dump off";

pub fn open(name: &str) -> serialport::Result<Box<dyn SerialPort>> {
    serialport::new(name, BAUD).timeout(READ_TIMEOUT).open()
}

/// Reads once: 0 bytes if quiet, an error if closed.
pub fn read_some(port: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    match port.read(buf) {
        Ok(0) => Err(io::Error::new(ErrorKind::UnexpectedEof, "port closed")),
        Ok(len) => Ok(len),
        Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => Ok(0),
        Err(e) => Err(e),
    }
}

/// Picks only the bridge's IDs, so no other device is opened.
fn pick_port(ports: &[SerialPortInfo]) -> Option<String> {
    let is_bridge = |port: &&SerialPortInfo| {
        // skip each macOS port's dial-in twin because it blocks on DCD
        let dial_in = port.port_name.starts_with("/dev/tty.");
        matches!(&port.port_type, SerialPortType::UsbPort(usb)
            if !dial_in && BRIDGE_USB_IDS.contains(&(usb.vid, usb.pid)))
    };
    let found = ports.iter().rfind(is_bridge);
    found.map(|port| port.port_name.clone())
}

pub fn detect_port() -> Option<String> {
    // treat a failed listing as no port
    // because callers retry or report it
    pick_port(&serialport::available_ports().ok()?)
}

/// Returns the USB (vendor, product) of the named port.
pub fn usb_id(name: &str) -> Option<(u16, u16)> {
    // treat a failed listing as unknown because the caller reports it
    let ports = serialport::available_ports().ok()?;
    let port = ports.into_iter().find(|port| port.port_name == name)?;
    match port.port_type {
        SerialPortType::UsbPort(usb) => Some((usb.vid, usb.pid)),
        _ => None,
    }
}

/// Splits bytes into lines of bounded length.
#[derive(Default)]
struct Lines(Vec<u8>);

impl Lines {
    /// Calls `out` for each finished line; stops once `out` returns false.
    fn push(&mut self, bytes: &[u8], mut out: impl FnMut(String) -> bool) -> bool {
        for &byte in bytes {
            if byte == b'\n' {
                let line = String::from_utf8_lossy(&self.0).into_owned();
                self.0.clear();
                if !out(line) {
                    return false;
                }
            } else if self.0.len() < MAX_LINE_LEN {
                self.0.push(byte);
            }
        }
        true
    }
}

/// What the reader thread shares with the owner of the console.
#[derive(Clone)]
struct Reader {
    writer: Arc<Mutex<Option<Box<dyn SerialPort>>>>,
    stop: Arc<AtomicBool>,
    tx: SyncSender<Event>,
}

impl Reader {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Waits for room; returns false once nothing will take it.
    fn deliver(&self, mut event: Event) -> bool {
        loop {
            match self.tx.try_send(event) {
                Ok(()) => return true,
                Err(TrySendError::Full(unsent)) if !self.stopped() => event = unsent,
                Err(_) => return false,
            }
            thread::sleep(QUEUE_FULL_DELAY);
        }
    }

    /// Reports a status once, however often it repeats.
    fn status(&self, last: &mut String, status: String) {
        if status != *last {
            last.clone_from(&status);
            self.deliver(Event::SerialStatus(status));
        }
    }

    /// Opens the port and turns the raw dump on, unless stopping.
    fn connect(&self, name: &str) -> Result<Box<dyn SerialPort>, String> {
        let busy = |e| format!("{name}: {e}, perhaps because another console has the port open");
        let mut port = open(name).map_err(busy)?;
        // continue without DTR because not every port has the line
        let _ = port.write_data_terminal_ready(true);
        let mut writer = port.try_clone().map_err(|e| format!("{name}: {e}"))?;
        let mut slot = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        if !self.stopped() {
            writer
                .write_all(RAW_ON)
                .map_err(|e| format!("{name}: {e}"))?;
            *slot = Some(writer);
        }
        Ok(port)
    }

    /// Forwards lines until the port fails, or returns None on shutdown.
    fn follow(&self, port: &mut Box<dyn SerialPort>) -> Option<io::Error> {
        let mut buf = [0; READ_BUFFER_LEN];
        let mut lines = Lines::default();
        while !self.stopped() {
            let len = match read_some(port, &mut buf) {
                Ok(len) => len,
                Err(e) => return Some(e),
            };
            if !lines.push(&buf[..len], |line| self.deliver(Event::Line(line))) {
                break;
            }
        }
        None
    }

    fn run(self, fixed_port: Option<String>) {
        let mut last = String::new();
        while !self.stopped() {
            let Some(name) = fixed_port.clone().or_else(detect_port) else {
                let missing = "bridge serial port not found, so plug the bridge in or use --port";
                self.status(&mut last, missing.into());
                thread::sleep(RETRY_DELAY);
                continue;
            };
            let mut port = match self.connect(&name) {
                Ok(port) => port,
                Err(error) => {
                    self.status(&mut last, error);
                    thread::sleep(OPEN_RETRY_DELAY);
                    continue;
                }
            };
            last.clear();
            if self.stopped() || !self.deliver(Event::SerialOpen(name.clone())) {
                return;
            }
            let Some(error) = self.follow(&mut port) else {
                return;
            };
            *self.writer.lock().unwrap_or_else(PoisonError::into_inner) = None;
            self.status(&mut last, format!("{name}: {error}. Reconnecting..."));
            thread::sleep(RETRY_DELAY);
        }
    }
}

/// Reads until `ack` appears, the port fails or the timeout passes.
fn wait_for_ack(port: &mut impl Read, ack: &[u8], timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let mut seen = Vec::new();
    let mut buf = [0; READ_BUFFER_LEN];
    while Instant::now() < deadline {
        let Ok(len) = read_some(port, &mut buf) else {
            return false;
        };
        seen.extend_from_slice(&buf[..len]);
        if seen.windows(ack.len()).any(|window| window == ack) {
            return true;
        }
        // keep only what could still start the acknowledgement
        seen.drain(..seen.len().saturating_sub(ack.len() - 1));
    }
    false
}

/// Owns the reader thread; dropping it turns the raw dump off again.
pub struct Console {
    shared: Reader,
    thread: Option<JoinHandle<()>>,
}

impl Console {
    /// Returns whether `raw off` was acknowledged, or None without a port.
    pub fn shutdown(&mut self) -> Option<bool> {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            // continue after a panicked reader because its message is already printed
            let _ = thread.join();
        }
        let writer = self.shared.writer.lock();
        let mut port = writer.unwrap_or_else(PoisonError::into_inner).take()?;
        let sent = port.write_all(RAW_OFF).is_ok();
        Some(sent && wait_for_ack(&mut port, RAW_OFF_ACK, ACK_TIMEOUT))
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        // ignore the acknowledgement because a drop has no caller to tell
        self.shutdown();
    }
}

pub fn spawn(fixed_port: Option<String>, tx: SyncSender<Event>) -> Console {
    let shared = Reader {
        writer: Arc::default(),
        stop: Arc::default(),
        tx,
    };
    let reader = shared.clone();
    let thread = Some(thread::spawn(move || reader.run(fixed_port)));
    Console { shared, thread }
}

#[cfg(test)]
mod tests {
    use serialport::UsbPortInfo;

    use super::*;

    fn usb(name: &str, vid: u16, pid: u16) -> SerialPortInfo {
        let info = UsbPortInfo {
            vid,
            pid,
            serial_number: None,
            manufacturer: None,
            product: None,
        };
        SerialPortInfo {
            port_name: name.into(),
            port_type: SerialPortType::UsbPort(info),
        }
    }

    #[test]
    fn opens_only_the_bridge() {
        let others = [
            usb("/dev/cu.usbmodem1", 0x2E8A, 0x000A),
            usb("/dev/tty.usbmodem2", 0x1209, 0x0001),
        ];
        assert_eq!(pick_port(&others), None);
        let bridge = usb("/dev/cu.usbmodem2", 0x1209, 0x0001);
        let all = [others[0].clone(), bridge, others[1].clone()];
        assert_eq!(pick_port(&all).as_deref(), Some("/dev/cu.usbmodem2"));
    }

    #[test]
    fn lines_are_split_and_cut() {
        let mut lines = Lines::default();
        let mut out = Vec::new();
        let mut take = |line| {
            out.push(line);
            true
        };
        lines.push(b"ab", &mut take);
        lines.push(b"c\r\n\xff\n", &mut take);
        lines.push(&[b'x'; MAX_LINE_LEN + 10], &mut take);
        lines.push(b"\n", &mut take);
        assert_eq!(out[..2], ["abc\r".to_string(), "\u{fffd}".to_string()]);
        assert_eq!(out[2].len(), MAX_LINE_LEN);
    }

    #[test]
    fn a_closed_port_is_an_error_not_a_spin() {
        let mut buf = [0; 8];
        let error = read_some(&mut io::empty(), &mut buf).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::UnexpectedEof);
    }

    #[test]
    fn finds_an_acknowledgement_split_across_reads() {
        let mut port = (&b"[ 1.0 INFO ] diag: raw du"[..]).chain(&b"mp off\r\n"[..]);
        assert!(wait_for_ack(&mut port, RAW_OFF_ACK, ACK_TIMEOUT));
        let mut silent = &b"diag: raw dump on\r\n"[..];
        assert!(!wait_for_ack(&mut silent, RAW_OFF_ACK, ACK_TIMEOUT));
    }
}

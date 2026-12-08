//! The selftest's console port and macOS device of the bridge.

use std::io::{self, Write};
use std::thread;
use std::time::{Duration, Instant};

use bridge_core::CONSOLE_USB_ID;

use crate::events::{Event, Link, MacFrame};
use crate::{macos, serial};

/// Covers the host's latency and the lift after a gesture.
const COLLECT_SLACK: Duration = Duration::from_millis(700);
const REBOOT_GRACE: Duration = Duration::from_secs(3);
const PORT_WAIT: Duration = Duration::from_secs(20);
const DEVICE_WAIT: Duration = Duration::from_secs(40);
const RESCAN_INTERVAL: Duration = Duration::from_secs(1);
const POLL: Duration = Duration::from_millis(100);
const COMMAND_SETTLE: Duration = Duration::from_millis(200);
/// Bounds the frames of one gesture, far above any frame rate.
const MAX_FRAMES: usize = 8192;

pub struct Injected {
    pub frames: Vec<MacFrame>,
    /// Times the first decoded finger from the sending of the command.
    pub first_touch: Option<Duration>,
}

pub struct Bridge<'a> {
    pub port: String,
    device: u64,
    link: &'a Link,
}

fn wait_port(fixed: Option<&str>) -> Option<String> {
    let deadline = Instant::now() + PORT_WAIT;
    while Instant::now() < deadline {
        if let Some(port) = fixed.map(String::from).or_else(serial::detect_port)
            && serial::open(&port).is_ok()
        {
            return Some(port);
        }
        thread::sleep(POLL);
    }
    None
}

/// Writes the command and holds the port open until it is read.
fn send(port: &str, command: &str) -> io::Result<Instant> {
    let mut p = serial::open(port)?;
    p.write_all(format!("\r\n{command}\r\n").as_bytes())?;
    let written = Instant::now();
    thread::spawn(move || {
        thread::sleep(COMMAND_SETTLE);
        drop(p);
    });
    Ok(written)
}

/// Finds the emulated trackpad, rescanning since it reappears after every restart.
fn wait_device(link: &Link) -> Option<u64> {
    let deadline = Instant::now() + DEVICE_WAIT;
    while Instant::now() < deadline {
        // drop stale frames
        link.waiting().for_each(drop);
        let devices = macos::scan(&link.tx);
        let ours = devices.iter().find(|d| d.ours && !d.built_in);
        if let Some(device) = ours {
            return Some(device.device_id);
        }
        thread::sleep(RESCAN_INTERVAL);
    }
    None
}

impl<'a> Bridge<'a> {
    /// Sends the transport command and waits for the bridge and macOS to return.
    ///
    /// The error names the failed step and says why.
    pub fn switch(
        fixed: Option<&str>,
        transport: &str,
        link: &'a Link,
    ) -> Result<Self, (&'static str, String)> {
        let missing = || ("console", "bridge serial port not found".to_string());
        let name = wait_port(fixed).ok_or_else(missing)?;
        send(&name, transport).map_err(|e| ("switch", format!("{name}: {e}")))?;
        println!("switching to {transport} and waiting for the bridge and macOS");
        thread::sleep(REBOOT_GRACE);
        let gone = || ("console", "bridge did not come back".to_string());
        let port = wait_port(fixed).ok_or_else(gone)?;
        // expect the console-only device exactly while the bridge uses Bluetooth
        let on_bluetooth = serial::usb_id(&port) == Some(CONSOLE_USB_ID);
        if on_bluetooth != (transport == "bluetooth") {
            let detail = format!("the firmware did not switch to {transport}");
            return Err(("switch", detail));
        }
        let absent = || {
            let detail = "no emulated Magic Trackpad (family 129) appeared";
            ("macOS device", detail.to_string())
        };
        let device = wait_device(link).ok_or_else(absent)?;
        println!("macOS device {device:#x}, console {port}");
        Ok(Self { port, device, link })
    }

    /// Starts any device macOS has created since the last scan.
    pub fn rescan(&self) {
        macos::scan(&self.link.tx);
    }

    pub fn send(&self, command: &str) -> io::Result<Instant> {
        send(&self.port, command)
    }

    /// Sends `command` and collects the device's frames for the gesture's duration.
    pub fn inject(&self, command: &str, ms: u32) -> Injected {
        self.link.waiting().for_each(drop);
        let mut injected = Injected {
            frames: Vec::new(),
            first_touch: None,
        };
        let sent = match self.send(command) {
            Ok(written) => written,
            Err(e) => {
                eprintln!("{command}: {e}");
                return injected;
            }
        };
        let deadline = sent + Duration::from_millis(ms.into()) + COLLECT_SLACK;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            let frame = match self.link.rx.recv_timeout(left) {
                Ok(Event::MacFrame(frame)) if frame.device_id == self.device => frame,
                Ok(_) => continue,
                Err(_) => break,
            };
            if injected.first_touch.is_none() && frame.fingers.iter().any(|f| f.touching()) {
                injected.first_touch = Some(sent.elapsed());
            }
            if injected.frames.len() < MAX_FRAMES {
                injected.frames.push(frame);
            }
        }
        injected
    }
}

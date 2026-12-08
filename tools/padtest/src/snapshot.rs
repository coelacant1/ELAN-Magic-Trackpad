//! The headless commands: `--snapshot` and `--list`.

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use serialport::SerialPortType;

use crate::events::{self, Event, Link, MacDevice};
use crate::model::Model;
use crate::{macos, serial};

const CURSOR_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Follows the bridge for `duration`, then prints the summary.
pub fn run(
    model: &mut Model,
    link: &Link,
    duration: Duration,
    quit: &AtomicBool,
    mut console: serial::Console,
) -> ExitCode {
    let start = Instant::now();
    let deadline = start + duration;
    let mut next_cursor = start;
    let mut ever_connected = false;
    while !quit.load(Ordering::SeqCst) {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        if now >= next_cursor {
            if let Some(position) = macos::cursor() {
                model.cursor_sample(position);
            }
            next_cursor = now + CURSOR_POLL_INTERVAL;
        }
        let wait = deadline.min(next_cursor).saturating_duration_since(now);
        match link.rx.recv_timeout(wait) {
            Ok(event) => {
                ever_connected |= matches!(event, Event::SerialOpen(_));
                model.handle(event, Instant::now());
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    let raw_off = match console.shutdown() {
        None => "no port open",
        Some(true) => "sent, acknowledged by firmware",
        Some(false) => "sent, no acknowledgement seen",
    };
    // count what arrived before the reader stopped
    for event in link.waiting() {
        model.handle(event, Instant::now());
    }
    print!("{}", model.summary(elapsed));
    println!("raw off:           {raw_off}");
    match ever_connected {
        true => ExitCode::SUCCESS,
        false => ExitCode::from(crate::EXIT_NEVER_CONNECTED),
    }
}

fn describe(port: SerialPortType) -> String {
    match port {
        SerialPortType::UsbPort(usb) => {
            let product = usb.product.unwrap_or_default();
            format!("USB {:04X}:{:04X} {product}", usb.vid, usb.pid)
        }
        other => format!("{other:?}"),
    }
}

fn describe_device(d: &MacDevice) -> String {
    let built_in = if d.built_in { " built-in" } else { "" };
    let surface = d.surface_mm;
    let surface = surface.map_or(String::new(), |(w, h)| format!(" {w:.1}x{h:.1} mm"));
    let ours = if d.ours { " (emulated MT2: ours)" } else { "" };
    format!(
        "id {:#x} family {}{built_in}{surface}{ours}",
        d.device_id, d.family
    )
}

pub fn list() -> ExitCode {
    println!("serial ports:");
    match serialport::available_ports() {
        Ok(ports) => {
            for port in ports {
                println!("  {}  {}", port.port_name, describe(port.port_type));
            }
        }
        Err(e) => println!("  error: {e}"),
    }
    let bridge = serial::detect_port().unwrap_or_else(|| "none".into());
    println!("auto-detected bridge port: {bridge}");
    if macos::SUPPORTED {
        // discard contact frames because only the device list is printed
        let (tx, _rx) = events::queue();
        let devices = macos::scan(&tx);
        println!("multitouch devices:");
        if devices.is_empty() {
            println!("  none");
        }
        for device in &devices {
            println!("  {}", describe_device(device));
        }
    }
    ExitCode::SUCCESS
}

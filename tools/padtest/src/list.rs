//! `--list`: the serial ports and which one is the bridge.

use std::process::ExitCode;

use serialport::SerialPortType;

use crate::serial;

fn describe(port: SerialPortType) -> String {
    match port {
        SerialPortType::UsbPort(usb) => {
            let product = usb.product.unwrap_or_default();
            format!("USB {:04X}:{:04X} {product}", usb.vid, usb.pid)
        }
        other => format!("{other:?}"),
    }
}

pub fn run() -> ExitCode {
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
    ExitCode::SUCCESS
}

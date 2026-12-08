//! The bridge's serial port: finding, opening and reading it.

use std::io::{self, ErrorKind, Read};
use std::time::Duration;

use bridge_core::BRIDGE_USB_IDS;
use serialport::{SerialPort, SerialPortInfo, SerialPortType};

const BAUD: u32 = 115_200;
const READ_TIMEOUT: Duration = Duration::from_millis(50);
pub const READ_BUFFER_LEN: usize = 4096;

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
        // skip the dial-in twin of each macOS port (it blocks on DCD)
        let dial_in = port.port_name.starts_with("/dev/tty.");
        matches!(&port.port_type, SerialPortType::UsbPort(usb)
            if !dial_in && BRIDGE_USB_IDS.contains(&(usb.vid, usb.pid)))
    };
    let found = ports.iter().rfind(is_bridge);
    found.map(|port| port.port_name.clone())
}

pub fn detect_port() -> Option<String> {
    // treat a failed listing as no port (callers retry or report it)
    pick_port(&serialport::available_ports().ok()?)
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
    fn a_closed_port_is_an_error_not_a_spin() {
        let mut buf = [0; 8];
        let error = read_some(&mut io::empty(), &mut buf).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::UnexpectedEof);
    }
}

//! Asks running firmware to start the UF2 bootloader.
//!
//! The bridge takes `bootloader` on its serial console (the Pico firmware ignores it).
//! Seeed's own and Arduino firmware cannot be asked: their 1200-baud touch starts the
//! serial-only update mode, without the UF2 drive, so reset has to be double-tapped.

use std::io::Write;
use std::thread;
use std::time::Duration;

use serialport::SerialPortType;

const SEEED_VENDOR_ID: u16 = 0x2886;
/// Lists (vendor, product) of the two personalities and the console-only device.
const BRIDGE_USB_IDS: [(u16, u16); 3] = [(0x1209, 0x0001), (0x1209, 0x0002), (0x05AC, 0x0265)];
const BAUD: u32 = 115_200;
const BOOTLOADER_COMMAND: &[u8] = b"\r\nbootloader\r\n";
const SETTLE: Duration = Duration::from_millis(300);

#[derive(Debug, PartialEq, Eq)]
enum Port {
    Bridge,
    SeeedFirmware,
    Other,
}

fn classify(name: &str, vendor_id: u16, product_id: u16) -> Port {
    // skip the dial-in twin of each macOS port
    if name.starts_with("/dev/tty.") {
        Port::Other
    } else if vendor_id == SEEED_VENDOR_ID {
        Port::SeeedFirmware
    } else if BRIDGE_USB_IDS.contains(&(vendor_id, product_id)) {
        Port::Bridge
    } else {
        Port::Other
    }
}

fn send_command(name: &str) -> Result<(), String> {
    let mut port = serialport::new(name, BAUD)
        .open()
        .map_err(|error| error.to_string())?;
    port.write_all(BOOTLOADER_COMMAND)
        .map_err(|error| error.to_string())
}

/// Sends the command to every bridge and returns how many took it.
pub fn request_bootloader() -> Result<usize, String> {
    let ports = serialport::available_ports().map_err(|error| error.to_string())?;
    let mut asked = 0;
    for port in &ports {
        let SerialPortType::UsbPort(usb) = &port.port_type else {
            continue;
        };
        let name = &port.port_name;
        match classify(name, usb.vid, usb.pid) {
            Port::SeeedFirmware => {
                println!("uf2: {name} runs Seeed/Arduino firmware: double-tap the XIAO's reset");
            }
            Port::Bridge => match send_command(name) {
                Ok(()) => {
                    println!("uf2: sent 'bootloader' to {name}");
                    asked += 1;
                }
                Err(error) => eprintln!("uf2: {name}: {error}"),
            },
            Port::Other => {}
        }
    }
    thread::sleep(SETTLE);
    Ok(asked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_only_the_bridge() {
        assert_eq!(classify("/dev/cu.usbmodem1", 0x1209, 0x0002), Port::Bridge);
        assert_eq!(classify("/dev/ttyACM0", 0x05AC, 0x0265), Port::Bridge);
        assert_eq!(classify("/dev/tty.usbmodem1", 0x1209, 0x0002), Port::Other);
        assert_eq!(classify("COM3", 0x2886, 0x8045), Port::SeeedFirmware);
        assert_eq!(classify("COM4", 0x05AC, 0x0281), Port::Other);
    }
}

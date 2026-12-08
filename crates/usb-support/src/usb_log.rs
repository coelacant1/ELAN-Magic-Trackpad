//! Log lines and a console over a USB CDC-ACM serial port, for boards without a debug UART.
//!
//! While nothing reads the port, new output is dropped, so logging never blocks the firmware.
//! A bulk transfer ends at a packet shorter than the endpoint's size. Host drivers hold a
//! full packet back until the next one arrives, so the log goes out in short packets.

use embassy_futures::join::join;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::pipe::Pipe;
use embassy_usb::Builder;
use embassy_usb::class::cdc_acm::{CdcAcmClass, Receiver, Sender, State};
use embassy_usb::driver::Driver;

const MAX_PACKET_LEN: usize = 64;
const SHORT_PACKET_LEN: usize = MAX_PACKET_LEN - 1;
const MAX_LINE_LEN: usize = 96;
const LOG_BUFFER_LEN: usize = 4096;
const CONSOLE_QUEUE_LEN: usize = 4;

type Line = heapless::String<MAX_LINE_LEN>;

static LOG: Pipe<CriticalSectionRawMutex, LOG_BUFFER_LEN> = Pipe::new();

/// Holds the lines typed into the serial port.
pub static CONSOLE: Channel<CriticalSectionRawMutex, Line, CONSOLE_QUEUE_LEN> = Channel::new();

/// Buffers log output for the serial port; never blocks.
pub fn tap(bytes: &[u8]) {
    // drop what doesn't fit because nothing reads the port
    let _ = LOG.try_write(bytes);
}

pub struct UsbLog<'d, D: Driver<'d>> {
    class: CdcAcmClass<'d, D>,
}

impl<'d, D: Driver<'d>> UsbLog<'d, D> {
    pub fn new(builder: &mut Builder<'d, D>, state: &'d mut State<'d>) -> Self {
        let class = CdcAcmClass::new(builder, state, MAX_PACKET_LEN as u16);
        Self { class }
    }

    /// Sends the buffered log and queues typed lines in [`CONSOLE`].
    pub async fn run(self) -> ! {
        let (mut sender, mut receiver) = self.class.split();
        let (never, _) = join(send_log(&mut sender), read_console(&mut receiver)).await;
        never
    }
}

async fn send_log<'d, D: Driver<'d>>(sender: &mut Sender<'d, D>) -> ! {
    let mut packet = [0; SHORT_PACKET_LEN];
    loop {
        sender.wait_connection().await;
        let len = LOG.read(&mut packet).await;
        // drop the packet if the host disconnects meanwhile
        let _ = sender.write_packet(&packet[..len]).await;
    }
}

async fn read_console<'d, D: Driver<'d>>(receiver: &mut Receiver<'d, D>) -> ! {
    let mut packet = [0; MAX_PACKET_LEN];
    let mut lines = LineReader::default();
    loop {
        receiver.wait_connection().await;
        // read nothing from a host that disconnects meanwhile
        let len = receiver.read_packet(&mut packet).await.unwrap_or(0);
        for &byte in &packet[..len] {
            if let Some(line) = lines.accept(byte) {
                // drop the line if the console is behind
                let _ = CONSOLE.try_send(line);
            }
        }
    }
}

/// Collects typed bytes into lines.
#[derive(Default)]
struct LineReader {
    line: Line,
    is_overlong: bool,
}

impl LineReader {
    /// Keeps printable ASCII and returns the line that CR or LF completes.
    ///
    /// A line over the limit is dropped whole, because a cut command could write other bytes.
    fn accept(&mut self, byte: u8) -> Option<Line> {
        match byte {
            b'\r' | b'\n' if core::mem::take(&mut self.is_overlong) => {
                log::warn!("console: ignored a line over {MAX_LINE_LEN} characters");
                self.line.clear();
            }
            b'\r' | b'\n' if !self.line.is_empty() => return Some(core::mem::take(&mut self.line)),
            b' '..=b'~' => self.is_overlong |= self.line.push(byte.into()).is_err(),
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use super::*;

    #[test]
    fn overlong_line_is_dropped_whole() {
        let mut lines = LineReader::default();
        let typed = "w "
            .bytes()
            .chain([b'a'; MAX_LINE_LEN])
            .chain(*b"\r\nscan\r");
        let completed: Vec<Line> = typed.filter_map(|byte| lines.accept(byte)).collect();
        assert_eq!(completed, ["scan"]);
    }
}

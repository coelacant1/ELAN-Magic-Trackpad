//! The `log` backend of the firmware, which writes one timestamped line per record.
//!
//! Each line goes first to the platform's own output (a UART). It then goes to an optional
//! second consumer (a USB serial port).

#![no_std]

use core::cell::Cell;
use core::fmt::{self, Write};

use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;

const MAX_LINE_LEN: usize = 512;
const LINE_END: &[u8] = b"\r\n";

type Shared<T> = Mutex<CriticalSectionRawMutex, Cell<Option<T>>>;
type Output = fn(&str);
type Tap = fn(&[u8]);

static OUTPUT: Shared<Output> = Mutex::new(Cell::new(None));
static TAP: Shared<Tap> = Mutex::new(Cell::new(None));

/// Passes each log line to `tap` too, followed by CR LF.
pub fn set_tap(tap: fn(&[u8])) {
    TAP.lock(|t| t.set(Some(tap)));
}

/// Writes a line with CR LF at each break and the end.
pub fn write_crlf(line: &str, mut write: impl FnMut(&[u8])) {
    for (index, part) in line.split('\n').enumerate() {
        if index > 0 {
            write(LINE_END);
        }
        write(part.as_bytes());
    }
    write(LINE_END);
}

/// A line that drops what does not fit.
struct Line(heapless::String<MAX_LINE_LEN>);

impl Write for Line {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        s.chars()
            .try_for_each(|c| self.0.push(c).map_err(|_| fmt::Error))
    }
}

struct Logger;
static LOGGER: Logger = Logger;

impl log::Log for Logger {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        let ms = embassy_time::Instant::now().as_millis();
        let mut line = Line(heapless::String::new());
        // keep the truncated line because the error only says it's full
        let _ = write!(
            line,
            "[{:>7}.{:03} {:<5} {}] {}",
            ms / 1000,
            ms % 1000,
            record.level(),
            record.target(),
            record.args()
        );
        if let Some(output) = OUTPUT.lock(Cell::get) {
            output(&line.0);
        }
        if let Some(tap) = TAP.lock(Cell::get) {
            tap(line.0.as_bytes());
            tap(LINE_END);
        }
    }

    fn flush(&self) {}
}

/// Installs the logger, and `output` gets each line without its end.
///
/// Call once, before other tasks run.
pub fn install(output: fn(&str), level: log::LevelFilter) {
    OUTPUT.lock(|slot| slot.set(Some(output)));
    // SAFETY: unsound only with concurrent callers; boot calls this once
    unsafe {
        // fails only if a logger is already installed, which then stays
        let _ = log::set_logger_racy(&LOGGER);
        log::set_max_level_racy(level);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_break_and_the_end_become_cr_lf() {
        let mut out = heapless::Vec::<u8, 32>::new();
        write_crlf("a\nbc\n", |bytes| out.extend_from_slice(bytes).unwrap());
        assert_eq!(out, b"a\r\nbc\r\n\r\n");
    }

    #[test]
    fn a_long_line_is_cut() {
        let mut line = Line(heapless::String::new());
        for _ in 0..MAX_LINE_LEN {
            // ignore the full line because the test checks the cut
            let _ = line.write_str("ab");
        }
        assert_eq!(line.0.len(), MAX_LINE_LEN);
    }
}

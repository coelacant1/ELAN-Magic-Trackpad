//! The `log` backend: a UART and an optional second consumer.

use core::cell::{Cell, RefCell};
use core::fmt::Write;

use embassy_rp::Peri;
use embassy_rp::uart::{self, Blocking, Instance, TxPin, UartTx};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;

type LineTap = fn(&[u8]);
type Shared<T> = Mutex<CriticalSectionRawMutex, T>;

const MAX_LINE_LEN: usize = 512;
const LINE_END: &[u8] = b"\r\n";

static TX: Shared<RefCell<Option<UartTx<'static, Blocking>>>> = Mutex::new(RefCell::new(None));
static TAP: Shared<Cell<Option<LineTap>>> = Mutex::new(Cell::new(None));

/// Passes each log line to `tap` too (a USB serial port).
pub fn set_tap(tap: LineTap) {
    TAP.lock(|t| t.set(Some(tap)));
}

struct Logger;
static LOGGER: Logger = Logger;

/// A line that drops what does not fit.
struct Line(heapless::String<MAX_LINE_LEN>);

impl Write for Line {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        s.chars()
            .try_for_each(|c| self.0.push(c).map_err(|_| core::fmt::Error))
    }
}

fn write_uart(tx: &mut UartTx<'static, Blocking>, line: &str) {
    for (index, part) in line.split('\n').enumerate() {
        if index > 0 {
            // ignore a UART fault (there is nowhere to report it)
            let _ = tx.blocking_write(LINE_END);
        }
        let _ = tx.blocking_write(part.as_bytes());
    }
    let _ = tx.blocking_write(LINE_END);
}

impl log::Log for Logger {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        let ms = embassy_time::Instant::now().as_millis();
        let mut line = Line(heapless::String::new());
        // keep the truncated line (the error only says it is full)
        let _ = write!(
            line,
            "[{:>7}.{:03} {:<5} {}] {}",
            ms / 1000,
            ms % 1000,
            record.level(),
            record.target(),
            record.args()
        );
        TX.lock(|tx| {
            if let Some(tx) = tx.borrow_mut().as_mut() {
                write_uart(tx, &line.0);
            }
        });
        if let Some(tap) = TAP.lock(Cell::get) {
            tap(line.0.as_bytes());
            tap(LINE_END);
        }
    }

    fn flush(&self) {}
}

/// Installs the logger. Call once, before other tasks run.
pub fn init<T: Instance>(
    uart: Peri<'static, T>,
    tx_pin: Peri<'static, impl TxPin<T>>,
    baud: u32,
    level: log::LevelFilter,
) {
    let mut config = uart::Config::default();
    config.baudrate = baud;
    let tx = UartTx::new_blocking(uart, tx_pin, config);
    TX.lock(|slot| *slot.borrow_mut() = Some(tx));
    // SAFETY: unsound only with concurrent callers; boot calls this once
    unsafe {
        // fails only if a logger is already installed, which then stays
        let _ = log::set_logger_racy(&LOGGER);
        log::set_max_level_racy(level);
    }
}

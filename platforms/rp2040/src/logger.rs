//! The UART output of the `log` backend.

use core::cell::RefCell;

use embassy_rp::Peri;
use embassy_rp::uart::{self, Blocking, Instance, TxPin, UartTx};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;

pub use line_logger::set_tap;

type Shared<T> = Mutex<CriticalSectionRawMutex, T>;

static TX: Shared<RefCell<Option<UartTx<'static, Blocking>>>> = Mutex::new(RefCell::new(None));

fn write_uart(line: &str) {
    TX.lock(|tx| {
        if let Some(tx) = tx.borrow_mut().as_mut() {
            line_logger::write_crlf(line, |bytes| {
                // ignore a UART fault because there's nowhere to report it
                let _ = tx.blocking_write(bytes);
            });
        }
    });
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
    line_logger::install(write_uart, level);
}

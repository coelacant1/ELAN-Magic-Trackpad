//! The UART output of the `log` backend.
//!
//! A task writes the UART from a buffer, because blocking writes stall the task that logs.
//! Each line takes about 0.8 ms at 921600 baud. A full buffer drops output. After a panic no
//! task runs, so writes block instead.

use core::cell::RefCell;
use core::sync::atomic::{AtomicBool, Ordering};

use embassy_nrf::Peri;
use embassy_nrf::gpio::Pin;
use embassy_nrf::peripherals::UARTE0;
use embassy_nrf::uarte::{self, Baudrate, UarteTx};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::pipe::Pipe;

pub use line_logger::set_tap;

use crate::Irqs;

const UART_BUFFER_LEN: usize = 4096;
const UART_CHUNK_LEN: usize = 64;

type Shared<T> = Mutex<CriticalSectionRawMutex, T>;

static TX: Shared<RefCell<Option<UarteTx<'static>>>> = Mutex::new(RefCell::new(None));
static UART_BUFFER: Pipe<CriticalSectionRawMutex, UART_BUFFER_LEN> = Pipe::new();
static PANICKING: AtomicBool = AtomicBool::new(false);

/// Makes later lines block until the UART has them.
pub fn enter_panic() {
    PANICKING.store(true, Ordering::Relaxed);
}

/// Writes the buffered log to the UART. Run it in a task.
pub async fn drain_uart() -> ! {
    let mut chunk = [0u8; UART_CHUNK_LEN];
    loop {
        let len = UART_BUFFER.read(&mut chunk).await;
        // take the driver out because no lock may span the await
        if let Some(mut tx) = TX.lock(|t| t.borrow_mut().take()) {
            // ignore a UART fault because there's nowhere to report it
            let _ = tx.write(&chunk[..len]).await;
            TX.lock(|t| *t.borrow_mut() = Some(tx));
        }
    }
}

fn write_uart(line: &str) {
    if PANICKING.load(Ordering::Relaxed) {
        TX.lock(|tx| {
            if let Some(tx) = tx.borrow_mut().as_mut() {
                line_logger::write_crlf(line, |bytes| {
                    // ignore a UART fault because there's nowhere to report it
                    let _ = tx.blocking_write(bytes);
                });
            }
        });
    } else {
        line_logger::write_crlf(line, |bytes| {
            // drop what doesn't fit so nothing waits for the UART
            let _ = UART_BUFFER.try_write(bytes);
        });
    }
}

/// Installs the logger. Call once, before other tasks run.
pub fn init(
    uarte: Peri<'static, UARTE0>,
    tx_pin: Peri<'static, impl Pin>,
    baud: Baudrate,
    level: log::LevelFilter,
) {
    let mut config = uarte::Config::default();
    config.baudrate = baud;
    let tx = UarteTx::new(uarte, Irqs, tx_pin, config);
    TX.lock(|slot| *slot.borrow_mut() = Some(tx));
    line_logger::install(write_uart, level);
}

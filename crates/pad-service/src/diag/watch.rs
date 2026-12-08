//! The `watch` command: logs registers beside the latest touch, every 50 ms.

use core::fmt;

use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::digital::Wait;
use embedded_hal_async::i2c::I2c;
use i2c_hid::Input;

use super::{Console, MAX_WATCH_REGISTERS};
use crate::pump::restore_config;

const TICK_MS: u32 = 50;
const TICKS_PER_S: u32 = 1000 / TICK_MS;
const READS_PER_TICK: usize = 10;
const INTERRUPT_TIMEOUT_US: u32 = 5000;
const INPUT_READ_LEN: usize = 64;
const PTP_REPORT_ID: u8 = 0x04;
const NATIVE_REPORT_ID: u8 = 0x5C;
const STATUS_TIP: u8 = 0x02;
const BUTTON_PRESSED: u8 = 0x01;
const SIZE_NOT_MEASURED: u8 = 0xFF;

/// Summarizes the latest ELAN touch report (layout in the `diag` docs).
#[derive(Default)]
struct TouchSummary {
    contacts: u8,
    pressure: u8,
    button: u8,
}

impl TouchSummary {
    fn update(&mut self, report: &[u8]) {
        let &[
            id,
            status,
            _,
            _,
            _,
            _,
            _,
            _,
            count,
            button,
            pressure,
            size,
            ..,
        ] = report
        else {
            return;
        };
        let is_touching = status & STATUS_TIP != 0;
        let is_continuation = count == 0 && is_touching;
        if !matches!(id, PTP_REPORT_ID | NATIVE_REPORT_ID) || is_continuation {
            return;
        }
        self.contacts = if is_touching { count.max(1) } else { 0 };
        if size != SIZE_NOT_MEASURED {
            self.pressure = pressure;
        }
        self.button = button & BUTTON_PRESSED;
    }
}

struct Readings<'a> {
    regs: &'a [u16],
    values: [Option<[u8; 2]>; MAX_WATCH_REGISTERS],
}

impl fmt::Display for Readings<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (reg, value) in self.regs.iter().zip(self.values) {
            match value.map(u16::from_le_bytes) {
                Some(value) => write!(f, " {reg:04x}={value:5}")?,
                None => write!(f, " {reg:04x}=  NAK")?,
            }
        }
        Ok(())
    }
}

impl<I: I2c, P: Wait, D: DelayNs> Console<'_, I, P, D> {
    pub(super) async fn watch(&mut self, secs: u16, regs: &[u16]) {
        log::info!("diag: ---- watch {secs}s, regs {regs:04x?} ----");
        let mut touch = TouchSummary::default();
        for tick in 0..u32::from(secs) * TICKS_PER_S {
            for _ in 0..READS_PER_TICK {
                self.forward_input(&mut touch).await;
            }
            let mut values = [None; MAX_WATCH_REGISTERS];
            for (reg, value) in regs.iter().zip(&mut values) {
                *value = self.read_word(*reg).await;
            }
            log::info!(
                "watch {:5} n={} p={:3} b={}{}",
                tick * TICK_MS,
                touch.contacts,
                touch.pressure,
                touch.button,
                Readings { regs, values }
            );
        }
        log::info!("diag: ---- watch done ----");
    }

    /// Forwards a pending input report, so touches keep working.
    async fn forward_input(&mut self, touch: &mut TouchSummary) {
        if !self.pad.wait_interrupt_us(INTERRUPT_TIMEOUT_US).await {
            return;
        }
        let buf = &mut self.buf[..INPUT_READ_LEN];
        match self.pad.read_input(buf).await {
            Ok(Input::Report(report)) => {
                // ignore the result because any report this buffer holds fits
                let _ = self.link.forward(report);
                touch.update(report);
            }
            Ok(Input::Reset) => {
                log::warn!("pad: device reset itself, restoring configuration");
                restore_config(self.pad, self.link).await;
            }
            // skip a failed read because the pump counts errors after the watch
            Ok(Input::Empty) | Err(_) => {}
        }
    }
}

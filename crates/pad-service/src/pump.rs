//! The pad task: forwards input reports, applies commands and recovers the pad.

use embassy_futures::select::{Either, select};
use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::digital::Wait;
use embedded_hal_async::i2c::I2c;
use i2c_hid::{I2cHid, Input, ReportType};

use crate::diag::{Console, SCRATCH_LEN};
use crate::palm::{IDLE_POLL_MS, PalmMonitor};
use crate::{Link, MAX_REPORT, PadCommand};

/// Caps one input read; longer reports count as read errors.
const INPUT_READ_LEN: usize = 512;
const IDLE_POLL_US: u32 = IDLE_POLL_MS * 1000;
const ERROR_BACKOFF_MS: u32 = 2;
const MAX_CONSECUTIVE_ERRORS: u32 = 20;
const STUCK_INTERRUPT_MS: u32 = 5000;
const STUCK_INTERRUPT_CHECK_US: u32 = 100;
const MAX_STUCK_POLLS: u32 = STUCK_INTERRUPT_MS / ERROR_BACKOFF_MS;
const READ_ERROR_LOG_INTERVAL: u32 = 100;
const REPORT_ID_BITS: u8 = 64;

#[derive(Default)]
struct ReadHealth {
    total_errors: u32,
    consecutive_errors: u32,
    stuck_polls: u32,
}

impl ReadHealth {
    fn ok(&mut self) {
        self.consecutive_errors = 0;
        self.stuck_polls = 0;
    }

    fn error(&mut self) {
        self.consecutive_errors += 1;
        self.total_errors = self.total_errors.wrapping_add(1);
        if self.total_errors % READ_ERROR_LOG_INTERVAL == 1 {
            log::warn!("pad: input read error (total {})", self.total_errors);
        }
    }

    /// Counts consecutive backoffs that end with the interrupt still asserted.
    fn interrupt_still_pending(&mut self, pending: bool) {
        self.stuck_polls = if pending { self.stuck_polls + 1 } else { 0 };
    }

    fn needs_reinit(&self) -> bool {
        self.consecutive_errors >= MAX_CONSECUTIVE_ERRORS || self.stuck_polls >= MAX_STUCK_POLLS
    }
}

#[derive(Default)]
struct InputLog {
    /// Marks the report IDs read so far, modulo 64.
    seen_ids: u64,
    warned_oversized: bool,
}

impl InputLog {
    fn first_seen(&mut self, report: &[u8]) {
        let Some(&id) = report.first() else { return };
        let bit = 1 << (id % REPORT_ID_BITS);
        if self.seen_ids & bit == 0 {
            self.seen_ids |= bit;
            let len = report.len();
            log::info!("pad: first input report with id {id} ({len} bytes)");
        }
    }

    fn oversized(&mut self, len: usize) {
        if !self.warned_oversized {
            log::warn!("pad: dropping {len}-byte input reports (max {MAX_REPORT})");
            self.warned_oversized = true;
        }
    }
}

enum Wake {
    Interrupt,
    Idle,
    Command(PadCommand),
}

/// Writes the host's configuration back to a pad that has reset.
pub(crate) async fn restore_config<I: I2c, P: Wait, D: DelayNs>(
    pad: &mut I2cHid<I, P, D>,
    link: &Link,
) {
    for (id, payload) in link.restore_writes() {
        let written = pad.set_report(ReportType::Feature, id, &payload).await;
        if written.is_err() {
            log::warn!("pad: restoring feature {id} failed");
        }
    }
}

struct Pump<'a, I, P, D> {
    pad: I2cHid<I, P, D>,
    link: &'a Link,
    health: ReadHealth,
    input_log: InputLog,
    palm: PalmMonitor,
    /// Holds an input report or a diagnostic read.
    scratch: [u8; SCRATCH_LEN],
}

/// Forwards input reports to the link and applies its queued commands.
pub async fn run<I: I2c, P: Wait, D: DelayNs>(pad: I2cHid<I, P, D>, link: &Link) -> ! {
    let palm = PalmMonitor::new(pad.descriptor().vendor_id);
    let pump = Pump {
        pad,
        link,
        health: ReadHealth::default(),
        input_log: InputLog::default(),
        palm,
        scratch: [0; SCRATCH_LEN],
    };
    pump.run().await
}

impl<I: I2c, P: Wait, D: DelayNs> Pump<'_, I, P, D> {
    async fn run(mut self) -> ! {
        loop {
            // apply commands first so a stuck interrupt cannot starve them
            while let Ok(command) = self.link.commands.try_receive() {
                self.apply(command).await;
            }
            match self.wait_for_work().await {
                Wake::Interrupt => self.read_input().await,
                // poll on a timer too because a palm produces no reports
                Wake::Idle => self.palm.poll(&mut self.pad, self.link).await,
                Wake::Command(command) => self.apply(command).await,
            }
        }
    }

    async fn wait_for_work(&mut self) -> Wake {
        let interrupt = self.pad.wait_interrupt_us(IDLE_POLL_US);
        match select(interrupt, self.link.commands.receive()).await {
            Either::First(true) => Wake::Interrupt,
            Either::First(false) => Wake::Idle,
            Either::Second(command) => Wake::Command(command),
        }
    }

    async fn apply(&mut self, command: PadCommand) {
        match command {
            PadCommand::WriteConfig { id, payload } => {
                let written = self.pad.set_report(ReportType::Feature, id, &payload);
                if written.await.is_err() {
                    log::warn!("pad: SET_REPORT feature {id} failed");
                }
            }
            PadCommand::Diag(command) => {
                let mut console = Console {
                    pad: &mut self.pad,
                    link: self.link,
                    buf: &mut self.scratch,
                };
                console.execute(command).await;
            }
        }
    }

    async fn read_input(&mut self) {
        let buf = &mut self.scratch[..INPUT_READ_LEN];
        match self.pad.read_input(buf).await {
            Ok(Input::Report(report)) => {
                self.health.ok();
                let is_forwarded = self.link.forward(report);
                self.input_log.first_seen(report);
                if !is_forwarded {
                    self.input_log.oversized(report.len());
                }
                if self.palm.count_report() {
                    self.palm.poll(&mut self.pad, self.link).await;
                }
                return;
            }
            Ok(Input::Reset) => {
                log::warn!("pad: device reset itself, restoring configuration");
                self.health.ok();
                restore_config(&mut self.pad, self.link).await;
                return;
            }
            Ok(Input::Empty) => {}
            Err(_) => self.health.error(),
        }
        self.back_off().await;
    }

    /// Resets the pad once reads keep failing or the interrupt stays asserted.
    async fn back_off(&mut self) {
        self.pad.delay_ms(ERROR_BACKOFF_MS).await;
        let pending = self.pad.wait_interrupt_us(STUCK_INTERRUPT_CHECK_US).await;
        self.health.interrupt_still_pending(pending);
        if !self.health.needs_reinit() {
            return;
        }
        log::warn!(
            "pad: {} consecutive read errors, INT stuck for {} polls: re-initializing",
            self.health.consecutive_errors,
            self.health.stuck_polls
        );
        if self.pad.power_on_and_reset().await.is_err() {
            log::warn!("pad: reset during recovery failed");
        }
        restore_config(&mut self.pad, self.link).await;
        self.health.ok();
    }
}

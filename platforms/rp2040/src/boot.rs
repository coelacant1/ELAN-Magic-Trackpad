//! Resets and the watchdog.
//!
//! A boot request survives a warm reset in a scratch register of the watchdog, but
//! power-on clears it.
//!
//! The ROM reboots to BOOTSEL through the watchdog. With the reset selection that embassy
//! leaves in PSM.WDSEL (everything but the oscillators), the bootloader never enumerates on
//! USB. So the reset values from the datasheet are restored first.

use core::cell::{Cell, RefCell};

use bridge_core::boot::BootRequest;
use embassy_rp::Peri;
use embassy_rp::pac;
use embassy_rp::peripherals::WATCHDOG;
use embassy_rp::watchdog::{ResetReason, Watchdog};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::{Duration, Timer};

const BOOT_REQUEST_SCRATCH_REGISTER: usize = 4;
const LOG_DRAIN_CYCLES: u32 = 1_000_000;
const FEEDS_PER_TIMEOUT: u32 = 6;
const MIN_FEED_INTERVAL_MS: u64 = 50;
const WATCHDOG_CTRL_RESET_VALUE: u32 = 0x0700_0000;
const PSM_WDSEL_RESET_VALUE: u32 = 0;

type Shared<T> = Mutex<CriticalSectionRawMutex, T>;

static WATCHDOG_DRIVER: Shared<RefCell<Option<Watchdog>>> = Mutex::new(RefCell::new(None));
static WATCHDOG_TIMEOUT: Shared<Cell<Option<Duration>>> = Mutex::new(Cell::new(None));

fn with_watchdog<R>(f: impl FnOnce(&mut Watchdog) -> R) -> Option<R> {
    WATCHDOG_DRIVER.lock(|driver| driver.borrow_mut().as_mut().map(f))
}

/// Owner of the watchdog and of the reboot paths.
pub struct Boot;

impl Boot {
    pub fn new(watchdog: Peri<'static, WATCHDOG>) -> Self {
        let watchdog = Watchdog::new(watchdog);
        if watchdog.reset_reason() == Some(ResetReason::TimedOut) {
            log::warn!("boot: recovered from a watchdog reset (firmware had stopped responding)");
        }
        WATCHDOG_DRIVER.lock(|driver| *driver.borrow_mut() = Some(watchdog));
        Self
    }

    /// Reads and clears the request left by [`Boot::reboot_into`].
    pub fn take_request(&mut self) -> Option<BootRequest> {
        let raw = with_watchdog(|w| {
            let raw = w.get_scratch(BOOT_REQUEST_SCRATCH_REGISTER);
            w.set_scratch(BOOT_REQUEST_SCRATCH_REGISTER, 0);
            raw
        })?;
        BootRequest::decode(raw)
    }

    /// Starts the watchdog, after which [`feed_watchdog`] must run in a task.
    pub fn start_watchdog(&mut self, timeout: Duration) {
        WATCHDOG_TIMEOUT.lock(|t| t.set(Some(timeout)));
        with_watchdog(|w| {
            w.pause_on_debug(true);
            w.start(timeout);
        });
    }

    pub fn reboot_into(&mut self, request: BootRequest) -> ! {
        log::info!("boot: rebooting into {:?}", request);
        with_watchdog(|w| w.set_scratch(BOOT_REQUEST_SCRATCH_REGISTER, request.encode()));
        reset()
    }

    pub fn restart(&mut self) -> ! {
        log::info!("boot: restarting");
        reset()
    }

    pub fn reboot_to_bootloader(&mut self) -> ! {
        log::info!("boot: rebooting to BOOTSEL");
        reset_to_bootloader(0)
    }
}

fn reset() -> ! {
    cortex_m::asm::delay(LOG_DRAIN_CYCLES);
    with_watchdog(|w| w.trigger_reset());
    loop {
        cortex_m::asm::nop();
    }
}

pub async fn feed_watchdog() -> ! {
    loop {
        let mut wait_ms = MIN_FEED_INTERVAL_MS;
        if let Some(timeout) = WATCHDOG_TIMEOUT.lock(Cell::get) {
            with_watchdog(|w| w.feed(timeout));
            wait_ms = wait_ms.max(timeout.as_millis() / u64::from(FEEDS_PER_TIMEOUT));
        }
        Timer::after_millis(wait_ms).await;
    }
}

/// Resets into BOOTSEL, with the given USB interfaces of the bootloader disabled.
pub(crate) fn reset_to_bootloader(disabled_interfaces: u32) -> ! {
    with_watchdog(|w| w.stop());
    pac::WATCHDOG
        .ctrl()
        .write_value(pac::watchdog::regs::Ctrl(WATCHDOG_CTRL_RESET_VALUE));
    pac::PSM
        .wdsel()
        .write_value(pac::psm::regs::Wdsel(PSM_WDSEL_RESET_VALUE));
    embassy_rp::rom_data::reset_to_usb_boot(0, disabled_interfaces);
    loop {
        cortex_m::asm::nop();
    }
}

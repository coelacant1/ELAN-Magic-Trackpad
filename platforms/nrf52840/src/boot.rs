//! Resets, boot requests and the watchdog.
//!
//! A request survives a warm reset in POWER.GPREGRET2, but power-on and brown-out clear it.
//! GPREGRET is the register of the Adafruit nRF52 bootloader. The bootloader reads and clears
//! its own magic values there and leaves GPREGRET2 alone (Adafruit_nRF52_Bootloader
//! `src/main.c`, `check_dfu_mode`).
//!
//! The watchdog can't be stopped once started, and it keeps counting through a soft reset
//! (nRF52840 Product Specification, reset behavior). The bootloader reloads every enabled
//! reload register while it waits for a firmware file. A restarted application attaches to the
//! running watchdog, which works because every boot uses the same configuration.

use bridge_core::boot::BootRequest;
use embassy_nrf::Peri;
use embassy_nrf::pac;
use embassy_nrf::pac::wdt::vals::{Halt, Rr, Sleep};
use embassy_nrf::peripherals::WDT;
use embassy_nrf::wdt::{self, Watchdog};
use embassy_time::{Duration, Timer};

/// DFU_MAGIC_UF2_RESET of the bootloader: start the UF2 drive and its serial port.
const DFU_MAGIC_UF2_RESET: u8 = 0x57;
const NO_REQUEST: u8 = 0;
/// Lies outside the encoding of [`BootRequest`], whose high nibble is 0xA.
#[cfg(feature = "ble")]
const PAIRING_REQUEST: u8 = 0xB1;
#[cfg(feature = "ble")]
const BLUETOOTH_REQUEST: u8 = 0xB2;
const WDT_RELOAD_REGISTERS: usize = 8;
const WDT_TICKS_PER_SECOND: u64 = 32_768;
const LOG_DRAIN_CYCLES: u32 = 1_000_000;
const FEEDS_PER_TIMEOUT: u64 = 6;
const MIN_FEED_INTERVAL_MS: u64 = 50;
const DEFAULT_FEED_INTERVAL_MS: u64 = 250;

/// Owner of the watchdog and of the request the previous run left.
pub struct Boot {
    wdt: Option<Peri<'static, WDT>>,
    request: u8,
}

impl Boot {
    pub fn new(wdt: Peri<'static, WDT>) -> Self {
        let reasons = pac::POWER.resetreas().read();
        if reasons.dog() {
            log::warn!("boot: recovered from a watchdog reset (firmware had stopped responding)");
        }
        // clear them because the bootloader takes stale pin resets as button presses
        pac::POWER.resetreas().write_value(reasons);
        let request = pac::POWER.gpregret2().read().gpregret();
        pac::POWER.gpregret2().write(|w| w.set_gpregret(NO_REQUEST));
        Self {
            wdt: Some(wdt),
            request,
        }
    }

    /// Takes the request left by [`Boot::reboot_into`].
    pub fn take_request(&mut self) -> Option<BootRequest> {
        BootRequest::decode_byte(core::mem::replace(&mut self.request, NO_REQUEST))
    }

    /// Takes a request for Bluetooth; true asks for pairing too.
    #[cfg(feature = "ble")]
    pub fn take_bluetooth_request(&mut self) -> Option<bool> {
        let pairing = match self.request {
            PAIRING_REQUEST => true,
            BLUETOOTH_REQUEST => false,
            _ => return None,
        };
        self.request = NO_REQUEST;
        Some(pairing)
    }

    /// Starts the watchdog, after which [`feed_watchdog`] must run in a task.
    ///
    /// The watchdog counts while the CPU sleeps, so a deadlocked executor still resets.
    pub fn start_watchdog(&mut self, timeout: Duration) {
        let Some(wdt) = self.wdt.take() else { return };
        let mut config = wdt::Config::default();
        config.timeout_ticks = (timeout.as_millis() * WDT_TICKS_PER_SECOND / 1000) as u32;
        config.action_during_sleep = Sleep::Run;
        config.action_during_debug_halt = Halt::Pause;
        if Watchdog::try_new::<_, 1>(wdt, config).is_err() {
            log::warn!("boot: watchdog runs with another configuration; keeping it fed");
        }
    }

    pub fn reboot_into(&mut self, request: BootRequest) -> ! {
        log::info!("boot: rebooting into {:?}", request);
        reset_with(request.encode_byte())
    }
}

pub fn restart() -> ! {
    log::info!("boot: restarting");
    reset()
}

/// Restarts into Bluetooth pairing mode.
#[cfg(feature = "ble")]
pub fn reboot_into_pairing() -> ! {
    log::info!("boot: rebooting into Bluetooth pairing");
    reset_with(PAIRING_REQUEST)
}

/// Restarts on Bluetooth even if USB is powered.
#[cfg(feature = "ble")]
pub fn reboot_into_bluetooth() -> ! {
    log::info!("boot: rebooting into Bluetooth");
    reset_with(BLUETOOTH_REQUEST)
}

/// Resets into the bootloader's UF2 drive.
pub fn reboot_to_bootloader() -> ! {
    log::info!("boot: rebooting to the UF2 bootloader");
    pac::POWER
        .gpregret()
        .write(|w| w.set_gpregret(DFU_MAGIC_UF2_RESET));
    reset()
}

fn reset_with(request: u8) -> ! {
    pac::POWER.gpregret2().write(|w| w.set_gpregret(request));
    reset()
}

fn reset() -> ! {
    cortex_m::asm::delay(LOG_DRAIN_CYCLES);
    cortex_m::peripheral::SCB::sys_reset()
}

/// Reloads every enabled reload register, whoever started the watchdog.
pub async fn feed_watchdog() -> ! {
    loop {
        let enabled = pac::WDT.rren().read();
        for n in (0..WDT_RELOAD_REGISTERS).filter(|&n| enabled.rr(n)) {
            pac::WDT.rr(n).write(|w| w.set_rr(Rr::Reload));
        }
        Timer::after_millis(feed_interval_ms()).await;
    }
}

fn feed_interval_ms() -> u64 {
    if !pac::WDT.runstatus().read().runstatus() {
        return DEFAULT_FEED_INTERVAL_MS;
    }
    let timeout_ms = u64::from(pac::WDT.crv().read()) * 1000 / WDT_TICKS_PER_SECOND;
    (timeout_ms / FEEDS_PER_TIMEOUT).max(MIN_FEED_INTERVAL_MS)
}

//! Starts the Multiprotocol Service Layer (MPSL) and the SoftDevice Controller.
//!
//! MPSL provides its own critical section, which leaves its radio interrupts running, so a
//! Bluetooth build has no `single-core-critical-section`. You need libclang to build
//! `nrf-sdc-sys`.

use embassy_executor::Spawner;
use embassy_nrf::mode::Async;
use embassy_nrf::peripherals::{NVMC, RNG};
use embassy_nrf::{Peri, bind_interrupts, pac, rng};
use embassy_time::{Duration, Timer};
use nrf_sdc::mpsl::{self, MultiprotocolServiceLayer};
use nrf_sdc::{self as sdc, SoftdeviceController};
use static_cell::StaticCell;
use trouble_host::prelude::*;

use super::CONNECTIONS_MAX;

bind_interrupts!(struct Irqs {
    RNG => rng::InterruptHandler<RNG>;
    EGU0_SWI0 => mpsl::LowPrioInterruptHandler;
    CLOCK_POWER => mpsl::ClockInterruptHandler;
    RADIO => mpsl::HighPrioInterruptHandler;
    TIMER0 => mpsl::HighPrioInterruptHandler;
    RTC0 => mpsl::HighPrioInterruptHandler;
});

const L2CAP_TX_QUEUE: u8 = 3;
const L2CAP_RX_QUEUE: u8 = 3;
/// Follows TrouBLE's nrf52 peripheral example for one link and these queues.
const SDC_MEMORY_LEN: usize = 4720;
/// Counts the flash driver's timeslot session, which stores bonds.
const TIMESLOT_SESSIONS: usize = 1;
const STATIC_RANDOM_ADDRESS_MARK: u8 = 0b1100_0000;
const FAILURE_REPEAT: Duration = Duration::from_secs(10);

pub type Ble = SoftdeviceController<'static>;
pub type Flash = nrf_mpsl::Flash<'static>;

/// The peripherals that MPSL, the controller and the flash driver take.
pub struct Radio {
    pub mpsl: mpsl::Peripherals<'static>,
    pub sdc: sdc::Peripherals<'static>,
    pub rng: Peri<'static, RNG>,
    pub nvmc: Peri<'static, NVMC>,
}

/// Moves a [`Radio`] out of `embassy_nrf::Peripherals`, field by field.
macro_rules! radio_peripherals {
    ($p:ident) => {
        $crate::ble::radio::Radio {
            mpsl: nrf_sdc::mpsl::Peripherals::new(
                $p.RTC0,
                $p.TIMER0,
                $p.TEMP,
                $p.PPI_CH19,
                $p.PPI_CH30,
                $p.PPI_CH31,
            ),
            sdc: nrf_sdc::Peripherals::new(
                $p.PPI_CH17,
                $p.PPI_CH18,
                $p.PPI_CH20,
                $p.PPI_CH21,
                $p.PPI_CH22,
                $p.PPI_CH23,
                $p.PPI_CH24,
                $p.PPI_CH25,
                $p.PPI_CH26,
                $p.PPI_CH27,
                $p.PPI_CH28,
                $p.PPI_CH29,
            ),
            rng: $p.RNG,
            nvmc: $p.NVMC,
        }
    };
}
pub(crate) use radio_peripherals;

#[embassy_executor::task]
async fn mpsl_task(mpsl: &'static MultiprotocolServiceLayer<'static>) -> ! {
    mpsl.run().await
}

/// Starts the radio and returns its controller and flash driver. Call once.
pub async fn start(spawner: &Spawner, parts: Radio, keep_usb_clock: bool) -> (Ble, Flash) {
    // panic if called twice (here and below)
    // because the cells hold one radio
    static MPSL: StaticCell<MultiprotocolServiceLayer> = StaticCell::new();
    static TIMESLOTS: StaticCell<mpsl::SessionMem<TIMESLOT_SESSIONS>> = StaticCell::new();
    static RNG_DRIVER: StaticCell<rng::Rng<'static, Async>> = StaticCell::new();
    static SDC_MEMORY: StaticCell<sdc::Mem<SDC_MEMORY_LEN>> = StaticCell::new();

    let timeslots = TIMESLOTS.init(mpsl::SessionMem::new());
    let clock = rc_low_frequency_clock();
    let mpsl = match MultiprotocolServiceLayer::with_timeslots(parts.mpsl, Irqs, clock, timeslots) {
        Ok(mpsl) => MPSL.init(mpsl),
        Err(e) => fail("MPSL init", e).await,
    };
    // panic at startup if the task is spawned twice
    spawner.spawn(mpsl_task(mpsl).expect("mpsl task"));
    if keep_usb_clock {
        match mpsl.request_hfclk().await {
            // never release it, so MPSL keeps the crystal on between radio events
            Ok(clock) => core::mem::forget(clock),
            Err(e) => log::warn!("ble: could not hold the 32 MHz clock for USB: {:?}", e),
        }
    }
    let flash = nrf_mpsl::Flash::take(mpsl, parts.nvmc);
    let rng = RNG_DRIVER.init(rng::Rng::new(parts.rng, Irqs));
    let memory = SDC_MEMORY.init(sdc::Mem::new());
    match build_controller(parts.sdc, rng, mpsl, memory) {
        Ok(controller) => (controller, flash),
        Err(e) => fail("SoftDevice Controller init", e).await,
    }
}

/// Repeats the error, so a late console shows why Bluetooth failed.
pub async fn fail(what: &str, e: impl core::fmt::Debug) -> ! {
    loop {
        log::error!("ble: {what} failed: {:?}", e);
        Timer::after(FAILURE_REPEAT).await;
    }
}

/// Uses the RC oscillator, which MPSL calibrates against the 32 MHz crystal.
fn rc_low_frequency_clock() -> mpsl::raw::mpsl_clock_lfclk_cfg_t {
    mpsl::raw::mpsl_clock_lfclk_cfg_t {
        source: mpsl::raw::MPSL_CLOCK_LF_SRC_RC as u8,
        rc_ctiv: mpsl::raw::MPSL_RECOMMENDED_RC_CTIV as u8,
        rc_temp_ctiv: mpsl::raw::MPSL_RECOMMENDED_RC_TEMP_CTIV as u8,
        accuracy_ppm: mpsl::raw::MPSL_DEFAULT_CLOCK_ACCURACY_PPM as u16,
        skip_wait_lfclk_started: mpsl::raw::MPSL_DEFAULT_SKIP_WAIT_LFCLK_STARTED != 0,
    }
}

fn build_controller(
    peripherals: sdc::Peripherals<'static>,
    rng: &'static mut rng::Rng<'static, Async>,
    mpsl: &'static MultiprotocolServiceLayer<'static>,
    memory: &'static mut sdc::Mem<SDC_MEMORY_LEN>,
) -> Result<Ble, sdc::Error> {
    let packet_len = DefaultPacketPool::MTU as u16;
    sdc::Builder::new()?
        .support_adv()
        .support_peripheral()
        .peripheral_count(CONNECTIONS_MAX as u8)?
        .buffer_cfg(packet_len, packet_len, L2CAP_TX_QUEUE, L2CAP_RX_QUEUE)?
        .build(peripherals, rng, mpsl, memory)
}

/// Returns FICR.DEVICEADDR, the factory's random address, marked static random.
pub fn static_random_address() -> Address {
    let low = pac::FICR.deviceaddr(0).read().to_le_bytes();
    let high = pac::FICR.deviceaddr(1).read().to_le_bytes();
    Address::random([
        low[0],
        low[1],
        low[2],
        low[3],
        high[0],
        high[1] | STATIC_RANDOM_ADDRESS_MARK,
    ])
}

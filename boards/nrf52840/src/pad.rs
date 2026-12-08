//! Finds the touchpad on TWIM0 and prepares it.
//!
//! The bus runs at 400 kHz even on the internal pull-ups of about 13 kohm. They read without
//! errors on the XIAO over short wires. At 100 kHz, contacts drop with three or more fingers
//! because the pad sends one finger per report.

use embassy_executor::Spawner;
use embassy_nrf::Peri;
use embassy_nrf::gpio::{Input, Pull};
use embassy_nrf::peripherals::{P0_04, P0_05, P0_28, TWISPI0};
use embassy_nrf::twim::{self, Twim};
use embassy_sync::once_lock::OnceLock;
use embassy_time::Delay;
use pad_service::i2c_hid::I2cHid;
use pad_service::{BusState, PadInfo};
use platform_nrf52840::Irqs;
use platform_nrf52840::pad_bus::SettlingTwim;
use platform_nrf52840::pins::{has_external_pullups, high_with_pullups};
use static_cell::StaticCell;

use crate::LINK;

/// Copies bytes that are in flash, which DMA cannot read.
const TX_RAM_BUFFER_LEN: usize = 256;

type Bus = SettlingTwim<'static>;
type Parts = (Bus, Input<'static>, Delay);
pub type Pad = I2cHid<Bus, Input<'static>, Delay>;

/// Set once the touchpad is initialized.
pub static INFO: OnceLock<&'static PadInfo> = OnceLock::new();

pub struct Pins {
    pub twim: Peri<'static, TWISPI0>,
    pub sda: Peri<'static, P0_04>,
    pub scl: Peri<'static, P0_05>,
    pub interrupt: Peri<'static, P0_28>,
}

fn i2c_config(external_pullups: bool) -> twim::Config {
    let mut config = twim::Config::default();
    config.frequency = twim::Frequency::K400;
    config.sda_pullup = !external_pullups;
    config.scl_pullup = !external_pullups;
    config
}

/// A bus on which no touchpad answered yet.
pub struct Missing {
    parts: Parts,
    state: BusState,
}

/// Finds and initializes the touchpad; gives the bus back if none answers.
pub async fn bring_up(mut pins: Pins) -> Result<(Pad, &'static PadInfo), Missing> {
    let (sda_high, scl_high) = high_with_pullups(pins.sda.reborrow(), pins.scl.reborrow());
    let external_pullups = has_external_pullups(pins.sda.reborrow(), pins.scl.reborrow());
    let mode = match external_pullups {
        true => "400 kHz (external pull-ups)",
        false => "400 kHz (internal pull-ups)",
    };
    log::info!("i2c: {mode}");
    // panic if called twice because the bus holds the buffer
    static TX_RAM_BUFFER: StaticCell<[u8; TX_RAM_BUFFER_LEN]> = StaticCell::new();
    let buffer = TX_RAM_BUFFER.init([0; TX_RAM_BUFFER_LEN]);
    let config = i2c_config(external_pullups);
    let twim = Twim::new(pins.twim, Irqs, pins.sda, pins.scl, config, buffer);
    let interrupt = Input::new(pins.interrupt, Pull::Up);
    match pad_service::find((SettlingTwim::new(twim), interrupt, Delay)).await {
        Ok(mut pad) => {
            // panic if called twice because the cell holds one pad
            static CELL: StaticCell<PadInfo> = StaticCell::new();
            let info = CELL.init(pad_service::init_with_retry(&mut pad, &LINK).await);
            Ok((pad, info))
        }
        Err(parts) => Err(Missing {
            parts,
            state: BusState {
                mode,
                sda_high,
                scl_high,
            },
        }),
    }
}

/// Scans until a touchpad answers, then restarts into the normal startup.
pub async fn wait_for_one(missing: Missing) -> ! {
    log::warn!("pad: none found; running as a USB console until one answers");
    pad_service::wait_for_pad(missing.parts, &missing.state).await;
    log::info!("pad: found, restarting into the normal plan");
    platform_nrf52840::boot::restart()
}

#[embassy_executor::task]
async fn pump_task(pad: Pad) -> ! {
    pad_service::run(pad, &LINK).await
}

/// Publishes the pad's description and starts reading its reports.
pub fn start(pad: Pad, info: &'static PadInfo, spawner: &Spawner) {
    if INFO.init(info).is_err() {
        log::error!("pad: started twice");
    }
    // panic at startup if the task is spawned twice
    spawner.spawn(pump_task(pad).expect("pad task"));
}

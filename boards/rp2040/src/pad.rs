//! Finds the touchpad on I2C0 and prepares it.

use embassy_executor::Spawner;
use embassy_rp::Peri;
use embassy_rp::gpio::{Input, Pull};
use embassy_rp::i2c::{self, I2c};
use embassy_rp::peripherals::{I2C0, PIN_0, PIN_1, PIN_2};
use embassy_sync::once_lock::OnceLock;
use embassy_time::Delay;
use pad_service::i2c_hid::I2cHid;
use pad_service::{BusState, PadInfo};
use platform_rp2040::Irqs;
use platform_rp2040::boot::Boot;
use platform_rp2040::pins::{has_external_pullups, high_with_pullups};
use static_cell::StaticCell;

use crate::LINK;

const I2C_FAST_HZ: u32 = 400_000;
const I2C_STANDARD_HZ: u32 = 100_000;

type Bus = I2c<'static, I2C0, i2c::Async>;
type Parts = (Bus, Input<'static>, Delay);
pub type Pad = I2cHid<Bus, Input<'static>, Delay>;

/// Set once the touchpad is initialized.
pub static INFO: OnceLock<&'static PadInfo> = OnceLock::new();

pub struct Pins {
    pub i2c: Peri<'static, I2C0>,
    pub sda: Peri<'static, PIN_0>,
    pub scl: Peri<'static, PIN_1>,
    pub interrupt: Peri<'static, PIN_2>,
}

fn i2c_config(external_pullups: bool) -> i2c::Config {
    let mut config = i2c::Config::default();
    config.frequency = if external_pullups {
        I2C_FAST_HZ
    } else {
        I2C_STANDARD_HZ
    };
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
        false => "100 kHz (internal pull-ups)",
    };
    log::info!("i2c: {mode}");
    let config = i2c_config(external_pullups);
    let bus = I2c::new_async(pins.i2c, pins.scl, pins.sda, Irqs, config);
    let parts = (bus, Input::new(pins.interrupt, Pull::Up), Delay);
    match pad_service::find(parts).await {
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
pub async fn wait_for_one(missing: Missing, boot: &mut Boot) -> ! {
    log::warn!("pad: none found; running as a USB console until one answers");
    pad_service::wait_for_pad(missing.parts, &missing.state).await;
    log::info!("pad: found, restarting into the normal plan");
    boot.restart()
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

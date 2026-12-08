//! Finds the touchpad on I2C0 and prepares it.

use embassy_executor::Spawner;
use embassy_rp::Peri;
use embassy_rp::gpio::{Input, Pull};
use embassy_rp::i2c::{self, I2c};
use embassy_rp::peripherals::{I2C0, PIN_0, PIN_1, PIN_2};
use embassy_sync::once_lock::OnceLock;
use embassy_time::{Delay, Timer};
use pad_service::PadInfo;
use pad_service::i2c_hid::I2cHid;
use platform_rp2040::Irqs;
use platform_rp2040::boot::Boot;
use platform_rp2040::pins::{has_external_pullups, high_with_pullups};
use static_cell::StaticCell;

use crate::LINK;

const I2C_FAST_HZ: u32 = 400_000;
const I2C_STANDARD_HZ: u32 = 100_000;
const I2C_ADDRESSES: core::ops::Range<u8> = 0x08..0x78;
const RETRY_MS: u64 = 1000;
const SCANS_PER_STATUS: u32 = 5;
const SCANS_BEFORE_CONSOLE: u32 = 2;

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

/// The state of the I2C lines at boot, for the log.
#[derive(Clone, Copy)]
struct Lines {
    external_pullups: bool,
    sda_high: bool,
    scl_high: bool,
}

impl Lines {
    fn mode(self) -> &'static str {
        if self.external_pullups {
            "400 kHz (external pull-ups)"
        } else {
            "100 kHz (internal pull-ups)"
        }
    }

    fn config(self) -> i2c::Config {
        let mut config = i2c::Config::default();
        config.frequency = if self.external_pullups {
            I2C_FAST_HZ
        } else {
            I2C_STANDARD_HZ
        };
        config.sda_pullup = !self.external_pullups;
        config.scl_pullup = !self.external_pullups;
        config
    }
}

fn level(high: bool) -> &'static str {
    if high {
        "high"
    } else {
        "low (unpowered or shorted?)"
    }
}

/// A bus on which no touchpad answered yet.
pub struct Missing {
    parts: Parts,
    lines: Lines,
}

async fn scan(parts: Parts) -> Result<Pad, Parts> {
    pad_service::discover(parts.0, parts.1, parts.2, I2C_ADDRESSES).await
}

/// Finds and initializes the touchpad; gives the bus back if none answers.
pub async fn bring_up(mut pins: Pins) -> Result<(Pad, &'static PadInfo), Missing> {
    let (sda_high, scl_high) = high_with_pullups(pins.sda.reborrow(), pins.scl.reborrow());
    let lines = Lines {
        external_pullups: has_external_pullups(pins.sda.reborrow(), pins.scl.reborrow()),
        sda_high,
        scl_high,
    };
    log::info!("i2c: {}", lines.mode());
    let bus = I2c::new_async(pins.i2c, pins.scl, pins.sda, Irqs, lines.config());
    let mut parts = (bus, Input::new(pins.interrupt, Pull::Up), Delay);
    for attempt in 1..=SCANS_BEFORE_CONSOLE {
        match scan(parts).await {
            Ok(mut pad) => {
                let info = initialize(&mut pad).await;
                return Ok((pad, info));
            }
            Err(returned) => {
                log::warn!("pad: no I2C-HID device found (attempt {attempt})");
                parts = returned;
                Timer::after_millis(RETRY_MS).await;
            }
        }
    }
    Err(Missing { parts, lines })
}

/// Scans until a touchpad answers, then restarts into the normal startup.
pub async fn wait_for_one(missing: Missing, boot: &mut Boot) -> ! {
    log::warn!("pad: none found; running as a USB console until one answers");
    let Missing { mut parts, lines } = missing;
    let mut scans = 0u32;
    loop {
        scans = scans.wrapping_add(1);
        Timer::after_millis(RETRY_MS).await;
        match scan(parts).await {
            Ok(_) => {
                log::info!("pad: found, restarting into the normal plan");
                boot.restart()
            }
            Err(returned) => parts = returned,
        }
        if scans.is_multiple_of(SCANS_PER_STATUS) {
            log::warn!(
                "pad: nothing answers on I2C, {}, idle SDA {} SCL {}",
                lines.mode(),
                level(lines.sda_high),
                level(lines.scl_high)
            );
        }
    }
}

async fn initialize(pad: &mut Pad) -> &'static PadInfo {
    // call once (a second init of the cell panics)
    static CELL: StaticCell<PadInfo> = StaticCell::new();
    loop {
        match pad_service::init(pad, &LINK).await {
            Ok(info) => {
                log::info!(
                    "pad: touch report {:?}, {} finger slots",
                    info.layout.touch_report_id,
                    info.layout.fingers.len()
                );
                return CELL.init(info);
            }
            Err(e) => {
                log::error!("pad: init failed: {:?}, retrying", e);
                Timer::after_millis(RETRY_MS).await;
            }
        }
    }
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

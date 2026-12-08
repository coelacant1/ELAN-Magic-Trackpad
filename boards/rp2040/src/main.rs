//! Firmware for a Raspberry Pi Pico wired to the ELAN touchpad of a Dell XPS 15.
//!
//! Wiring: GP0 = SDA, GP1 = SCL, GP2 = INT (active low), 3V3, GND.
//! Debug log: GP4 = UART1 TX, 921600 baud.

#![no_std]
#![no_main]

mod console;
mod pad;
mod usb;

use bridge_core::Outcome;
use bridge_core::plan::{Plan, Strategy, plan};
use embassy_executor::Spawner;
use embassy_time::Duration;
use pad_service::Link;
use platform_rp2040::boot::Boot;
use platform_rp2040::storage::Storage;
use usb_support::{Bridge, DeviceState};
use usb_transport::Selection;

const STRATEGY: Strategy =
    Strategy::from_features(cfg!(feature = "variant-ptp"), cfg!(feature = "variant-mac"));

const WATCHDOG_TIMEOUT_MS: u64 = 1500;
const LOG_BAUD: u32 = 921_600;
const LOG_LEVEL: log::LevelFilter = log::LevelFilter::Info;
const PANIC_LOG_DRAIN_CYCLES: u32 = 10_000_000;

static LINK: Link = Link::new();
static DEVICE_STATE: DeviceState = DeviceState::new();

/// Saves the detected host, so the next power-on picks its personality.
#[embassy_executor::task]
async fn remember_host_task(mut storage: Storage) -> ! {
    let saved = storage.remembered_host();
    DEVICE_STATE
        .watch_host(saved, |host| storage.remember_host(host))
        .await
}

#[embassy_executor::task]
async fn watchdog_task() -> ! {
    platform_rp2040::boot::feed_watchdog().await
}

fn select_plan(boot: &mut Boot, storage: &mut Storage) -> Plan {
    let remembered = storage.remembered_host();
    log::info!("storage: remembered host {:?}", remembered);
    plan(STRATEGY, boot.take_request(), remembered)
}

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let p = embassy_rp::init(Default::default());
    platform_rp2040::logger::init(p.UART1, p.PIN_4, LOG_BAUD, LOG_LEVEL);
    if cfg!(feature = "usb-log") {
        platform_rp2040::logger::set_tap(usb_support::usb_log::tap);
    }
    log::info!("=== ELAN touchpad bridge (RP2040) ===");

    let mut boot = Boot::new(p.WATCHDOG);
    let mut storage = Storage::new(p.FLASH);
    let serial = storage.unique_serial();
    let plan = select_plan(&mut boot, &mut storage);
    log::info!("plan: {:?}", plan);
    boot.start_watchdog(Duration::from_millis(WATCHDOG_TIMEOUT_MS));
    // panic at startup if a task is spawned twice (here and below)
    spawner.spawn(watchdog_task().expect("watchdog task"));
    spawner.spawn(remember_host_task(storage).expect("storage task"));

    let pins = pad::Pins {
        i2c: p.I2C0,
        sda: p.PIN_0,
        scl: p.PIN_1,
        interrupt: p.PIN_2,
    };
    let (touchpad, info) = match pad::bring_up(pins).await {
        Ok(found) => found,
        Err(missing) => {
            let config = usb_support::no_pad_usb_config(serial);
            usb::start(usb::builder(p.USB, config), &spawner);
            pad::wait_for_one(missing, &mut boot).await
        }
    };
    pad::start(touchpad, info, &spawner);

    let config = usb_transport::personality_config(plan.variant, serial);
    let bridge = Bridge {
        link: &LINK,
        pad: info,
        device: &DEVICE_STATE,
    };
    let selection = Selection {
        plan,
        pairing_gesture: false,
    };
    let builder = usb::builder(p.USB, config);
    let start = |builder| usb::start(builder, &spawner);
    let outcome = usb_transport::run_personality(builder, bridge, selection, start).await;
    match outcome {
        Outcome::Reboot(request) => boot.reboot_into(request),
        Outcome::Bootloader => boot.reboot_to_bootloader(),
        Outcome::Pair => boot.restart(),
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    log::error!("PANIC: {}", info);
    cortex_m::asm::delay(PANIC_LOG_DRAIN_CYCLES);
    cortex_m::peripheral::SCB::sys_reset()
}

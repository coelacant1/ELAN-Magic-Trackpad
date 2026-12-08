//! Firmware for a Seeed Studio XIAO nRF52840 wired to the ELAN touchpad of a Dell XPS 15.
//!
//! Wiring: D4 (P0.04) = SDA, D5 (P0.05) = SCL, D2 (P0.28) = INT (active low), 3V3, GND.
//! Debug log: D6 (P1.11) = UART TX, 921600 baud.
//!
//! The image is loaded by the XIAO's Adafruit nRF52 UF2 bootloader
//! (Adafruit_nRF52_Bootloader `linker/nrf52840.ld`, `src/usb/uf2/uf2cfg.h`):
//!
//! | Flash address | Contents |
//! |---|---|
//! | 0x00000000 | Master boot record, 4 KB |
//! | 0x00001000 | This image, over the S140 SoftDevice that the XIAO ships with |
//! | 0x000EA000 | 40 KB the bootloader keeps for application data; UF2 files stop here |
//! | 0x000F3000 | The remembered host |
//! | 0x000F4000 | The bootloader, its parameter and settings pages |
//!
//! No SoftDevice is used, so the bootloader starts the image right after the boot record.
//! The bootloader's double-reset flag is the RAM word at 0x20007F7C, which it reads only
//! right after a reset.

#![no_std]
#![no_main]

mod console;
mod pad;
mod usb;

use bridge_core::Outcome;
use bridge_core::plan::{Plan, Strategy, plan};
use embassy_executor::Spawner;
use embassy_nrf::uarte::Baudrate;
use embassy_time::Duration;
use pad_service::Link;
use platform_nrf52840::boot::{self, Boot};
use platform_nrf52840::storage::{self, Storage};
use usb_support::{Bridge, DeviceState};
use usb_transport::Selection;

const STRATEGY: Strategy =
    Strategy::from_features(cfg!(feature = "variant-ptp"), cfg!(feature = "variant-mac"));

const WATCHDOG_TIMEOUT_MS: u64 = 1500;
const LOG_BAUD: Baudrate = Baudrate::Baud921600;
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
async fn uart_log_task() -> ! {
    platform_nrf52840::logger::drain_uart().await
}

#[embassy_executor::task]
async fn watchdog_task() -> ! {
    boot::feed_watchdog().await
}

fn select_plan(boot: &mut Boot, storage: &mut Storage) -> Plan {
    let remembered = storage.remembered_host();
    log::info!("storage: remembered host {:?}", remembered);
    plan(STRATEGY, boot.take_request(), remembered)
}

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let p = platform_nrf52840::init();
    platform_nrf52840::logger::init(p.UARTE0, p.P1_11, LOG_BAUD, LOG_LEVEL);
    if cfg!(feature = "usb-log") {
        platform_nrf52840::logger::set_tap(usb_support::usb_log::tap);
    }
    // panic at startup if a task is spawned twice (here and below)
    spawner.spawn(uart_log_task().expect("uart log task"));
    log::info!("=== ELAN touchpad bridge (XIAO nRF52840) ===");

    let mut boot = Boot::new(p.WDT);
    let serial = storage::unique_serial();
    boot.start_watchdog(Duration::from_millis(WATCHDOG_TIMEOUT_MS));
    spawner.spawn(watchdog_task().expect("watchdog task"));
    let mut storage = Storage::new(p.NVMC);
    let plan = select_plan(&mut boot, &mut storage);
    log::info!("plan: {:?}", plan);
    spawner.spawn(remember_host_task(storage).expect("storage task"));

    let pins = pad::Pins {
        twim: p.TWISPI0,
        sda: p.P0_04,
        scl: p.P0_05,
        interrupt: p.P0_28,
    };
    let (touchpad, info) = match pad::bring_up(pins).await {
        Ok(found) => found,
        Err(missing) => {
            let config = usb_support::no_pad_usb_config(serial);
            usb::start(usb::builder(p.USBD, config), &spawner);
            pad::wait_for_one(missing).await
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
    let builder = usb::builder(p.USBD, config);
    let start = |builder| usb::start(builder, &spawner);
    let outcome = usb_transport::run_personality(builder, bridge, selection, start).await;
    finish(outcome, &mut boot)
}

fn finish(outcome: Outcome, boot: &mut Boot) -> ! {
    match outcome {
        Outcome::Reboot(request) => boot.reboot_into(request),
        Outcome::Bootloader => boot::reboot_to_bootloader(),
        Outcome::Pair => boot::restart(),
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    platform_nrf52840::logger::enter_panic();
    log::error!("PANIC: {}", info);
    cortex_m::asm::delay(PANIC_LOG_DRAIN_CYCLES);
    cortex_m::peripheral::SCB::sys_reset()
}

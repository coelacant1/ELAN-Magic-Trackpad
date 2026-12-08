//! Builds the USB device and runs the personality the boot plan selects.

use bridge_core::plan::Plan;
use bridge_core::{Outcome, Variant};
use embassy_executor::Spawner;
use embassy_futures::select::{Either, select};
use embassy_rp::Peri;
use embassy_rp::peripherals::USB;
use embassy_rp::usb::Driver;
use embassy_usb::class::cdc_acm;
use embassy_usb::{Builder, UsbDevice};
use pad_service::PadInfo;
use personality_magic_trackpad::MagicTrackpad;
use personality_ptp::PtpPersonality;
use platform_rp2040::Irqs;
use platform_rp2040::reset_interface::ResetInterface;
use static_cell::StaticCell;
use usb_support::usb_log::UsbLog;
use usb_support::{Bridge, DeviceStateHandler};

use crate::console::console_task;
use crate::{DEVICE_STATE, LINK};

const DETECT_MAC_AFTER_MS: u32 = 3000;
const CONFIG_DESCRIPTOR_LEN: usize = 512;
const BOS_DESCRIPTOR_LEN: usize = 64;
const MSOS_DESCRIPTOR_LEN: usize = 64;
const CONTROL_BUFFER_LEN: usize = 320;

type UsbDriver = Driver<'static, USB>;
type UsbBuilder = Builder<'static, UsbDriver>;

#[embassy_executor::task]
async fn usb_task(mut usb: UsbDevice<'static, UsbDriver>) -> ! {
    loop {
        usb.run_until_suspend().await;
        DEVICE_STATE.clear_wake_request();
        let woken = select(usb.wait_resume(), DEVICE_STATE.wait_wake_request()).await;
        if let Either::Second(()) = woken {
            match usb.remote_wakeup().await {
                Ok(()) => log::info!("usb: remote wakeup"),
                Err(e) => log::warn!("usb: remote wakeup failed: {:?}", e),
            }
        }
    }
}

#[embassy_executor::task]
async fn usb_log_task(log: UsbLog<'static, UsbDriver>) -> ! {
    log.run().await
}

/// Returns the device builder. Call once (the buffers are static).
fn builder(usb: Peri<'static, USB>, config: embassy_usb::Config<'static>) -> UsbBuilder {
    static CONFIG: StaticCell<[u8; CONFIG_DESCRIPTOR_LEN]> = StaticCell::new();
    static BOS: StaticCell<[u8; BOS_DESCRIPTOR_LEN]> = StaticCell::new();
    static MSOS: StaticCell<[u8; MSOS_DESCRIPTOR_LEN]> = StaticCell::new();
    static CONTROL: StaticCell<[u8; CONTROL_BUFFER_LEN]> = StaticCell::new();
    static STATE_HANDLER: StaticCell<DeviceStateHandler> = StaticCell::new();
    let mut builder = Builder::new(
        Driver::new(usb, Irqs),
        config,
        CONFIG.init([0; CONFIG_DESCRIPTOR_LEN]),
        BOS.init([0; BOS_DESCRIPTOR_LEN]),
        MSOS.init([0; MSOS_DESCRIPTOR_LEN]),
        CONTROL.init([0; CONTROL_BUFFER_LEN]),
    );
    builder.handler(STATE_HANDLER.init(DeviceStateHandler(&DEVICE_STATE)));
    builder
}

/// Adds the reset interface and the serial log, then runs the device.
fn start(mut builder: UsbBuilder, spawner: &Spawner) {
    static RESET: StaticCell<ResetInterface> = StaticCell::new();
    RESET.init(ResetInterface::default()).install(&mut builder);
    if cfg!(feature = "usb-log") {
        static STATE: StaticCell<cdc_acm::State> = StaticCell::new();
        let log = UsbLog::new(&mut builder, STATE.init(cdc_acm::State::new()));
        // panic at startup if a task is spawned twice (here and below)
        spawner.spawn(usb_log_task(log).expect("usb log task"));
        spawner.spawn(console_task().expect("console task"));
    }
    spawner.spawn(usb_task(builder.build()).expect("usb task"));
}

/// Presents the serial console alone, for a board without a touchpad.
pub fn start_console(usb: Peri<'static, USB>, serial: &'static str, spawner: &Spawner) {
    let builder = builder(usb, usb_support::no_pad_usb_config(serial));
    start(builder, spawner);
}

pub async fn run_personality(
    usb: Peri<'static, USB>,
    serial: &'static str,
    plan: &Plan,
    info: &'static PadInfo,
    spawner: &Spawner,
) -> Outcome {
    let bridge = Bridge {
        link: &LINK,
        pad: info,
        device: &DEVICE_STATE,
    };
    match plan.variant {
        Variant::WindowsPtp => {
            let builder = builder(usb, personality_ptp::usb_config(serial));
            run_ptp(builder, bridge, plan, spawner).await
        }
        Variant::MacTrackpad => {
            let builder = builder(usb, personality_magic_trackpad::usb_config(serial));
            run_magic_trackpad(builder, bridge, spawner).await
        }
    }
}

async fn run_ptp(
    mut builder: UsbBuilder,
    bridge: Bridge<'static>,
    plan: &Plan,
    spawner: &Spawner,
) -> Outcome {
    static RESOURCES: StaticCell<personality_ptp::Resources> = StaticCell::new();
    let options = personality_ptp::Options {
        host: plan.host,
        detect_mac_after_ms: plan.detect_mac.then_some(DETECT_MAC_AFTER_MS),
        pairing_gesture: false,
    };
    let resources = RESOURCES.init(Default::default());
    let personality = PtpPersonality::usb(&mut builder, resources, bridge, options);
    start(builder, spawner);
    personality.run().await
}

async fn run_magic_trackpad(
    mut builder: UsbBuilder,
    bridge: Bridge<'static>,
    spawner: &Spawner,
) -> Outcome {
    static RESOURCES: StaticCell<personality_magic_trackpad::Resources> = StaticCell::new();
    let resources = RESOURCES.init(Default::default());
    let personality = MagicTrackpad::usb(&mut builder, resources, bridge, Default::default());
    start(builder, spawner);
    personality.run().await
}

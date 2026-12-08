//! A board's USB device: its buffers, its task and the personality the boot plan selects.
//!
//! The device holds static memory, so a board builds one per boot.

#![no_std]

use bridge_core::plan::Plan;
use bridge_core::{Outcome, Variant};
use embassy_futures::select::{Either, select};
use embassy_usb::class::cdc_acm;
use embassy_usb::driver::Driver;
use embassy_usb::{Builder, Config, UsbDevice};
use personality_magic_trackpad::MagicTrackpad;
use personality_ptp::PtpPersonality;
use static_cell::StaticCell;
use usb_support::usb_log::UsbLog;
use usb_support::{Bridge, DeviceState, DeviceStateHandler};

const DETECT_MAC_AFTER_MS: u32 = 3000;
const CONFIG_DESCRIPTOR_LEN: usize = 512;
const BOS_DESCRIPTOR_LEN: usize = 64;
const MSOS_DESCRIPTOR_LEN: usize = 64;
const CONTROL_BUFFER_LEN: usize = 320;

/// Which personality to run, and how.
pub struct Selection {
    pub plan: Plan,
    /// Ends the personality with `Outcome::Pair` for a finger held in each corner.
    pub pairing_gesture: bool,
}

pub fn personality_config(variant: Variant, serial: &'static str) -> Config<'static> {
    match variant {
        Variant::WindowsPtp => personality_ptp::usb_config(serial),
        Variant::MacTrackpad => personality_magic_trackpad::usb_config(serial),
    }
}

/// Returns the device builder, reporting to `state`. Call once.
pub fn builder<D: Driver<'static>>(
    driver: D,
    config: Config<'static>,
    state: &'static DeviceState,
) -> Builder<'static, D> {
    // panic if called twice because the buffers are static
    static CONFIG: StaticCell<[u8; CONFIG_DESCRIPTOR_LEN]> = StaticCell::new();
    static BOS: StaticCell<[u8; BOS_DESCRIPTOR_LEN]> = StaticCell::new();
    static MSOS: StaticCell<[u8; MSOS_DESCRIPTOR_LEN]> = StaticCell::new();
    static CONTROL: StaticCell<[u8; CONTROL_BUFFER_LEN]> = StaticCell::new();
    static STATE_HANDLER: StaticCell<DeviceStateHandler> = StaticCell::new();
    let mut builder = Builder::new(
        driver,
        config,
        CONFIG.init([0; CONFIG_DESCRIPTOR_LEN]),
        BOS.init([0; BOS_DESCRIPTOR_LEN]),
        MSOS.init([0; MSOS_DESCRIPTOR_LEN]),
        CONTROL.init([0; CONTROL_BUFFER_LEN]),
    );
    builder.handler(STATE_HANDLER.init(DeviceStateHandler(state)));
    builder
}

/// Adds the serial log interface. Call once.
pub fn serial_log<D: Driver<'static>>(builder: &mut Builder<'static, D>) -> UsbLog<'static, D> {
    static STATE: StaticCell<cdc_acm::State> = StaticCell::new();
    UsbLog::new(builder, STATE.init(cdc_acm::State::new()))
}

/// Runs the device and wakes a suspended host when `state` asks.
pub async fn run<D: Driver<'static>>(mut usb: UsbDevice<'static, D>, state: &DeviceState) -> ! {
    loop {
        usb.run_until_suspend().await;
        state.clear_wake_request();
        let woken = select(usb.wait_resume(), state.wait_wake_request()).await;
        if let Either::Second(()) = woken {
            match usb.remote_wakeup().await {
                Ok(()) => log::info!("usb: remote wakeup"),
                Err(e) => log::warn!("usb: remote wakeup failed: {:?}", e),
            }
        }
    }
}

/// Adds the interfaces, starts the device with `start`, runs the personality.
pub async fn run_personality<D: Driver<'static>>(
    mut builder: Builder<'static, D>,
    bridge: Bridge<'static>,
    selection: Selection,
    start: impl FnOnce(Builder<'static, D>),
) -> Outcome {
    let Selection {
        plan,
        pairing_gesture,
    } = selection;
    match plan.variant {
        Variant::WindowsPtp => {
            static RESOURCES: StaticCell<personality_ptp::Resources> = StaticCell::new();
            let options = personality_ptp::Options {
                host: plan.host,
                detect_mac_after_ms: plan.detect_mac.then_some(DETECT_MAC_AFTER_MS),
                pairing_gesture,
            };
            let resources = RESOURCES.init(Default::default());
            let personality = PtpPersonality::usb(&mut builder, resources, bridge, options);
            start(builder);
            personality.run().await
        }
        Variant::MacTrackpad => {
            static RESOURCES: StaticCell<personality_magic_trackpad::Resources> = StaticCell::new();
            let options = personality_magic_trackpad::Options {
                pairing_gesture,
                ..Default::default()
            };
            let resources = RESOURCES.init(Default::default());
            let personality = MagicTrackpad::usb(&mut builder, resources, bridge, options);
            start(builder);
            personality.run().await
        }
    }
}

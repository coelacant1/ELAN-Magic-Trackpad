//! Bluetooth LE: the radio, the host stack and the personality served over GATT.
//!
//! If the last USB host was a Mac, the board serves a Magic Trackpad 2 (with Apple's IDs).
//! Otherwise it serves the Precision Touchpad personality with the gesture engine's mouse and
//! keyboard.
//!
//! A pairing request is a finger held in each corner, or the `pair` console command. After a
//! request, or if no bond is stored, the board is discoverable and accepts one new bond. That
//! bond replaces the stored one. Otherwise only the bonded host may stay connected.

mod connection;
pub mod led;
pub mod radio;
mod session;

use ble_hid::{
    Bonds, GattSink, Hid, InputQueue, MAX_ATTRIBUTES, MagicTrackpadReports, PtpReports, Table,
    TableMemory, add_gap,
};
use bridge_core::plan::Strategy;
use bridge_core::{HostOs, Outcome, Variant};
use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use pad_service::PadInfo;
use personality_magic_trackpad::{self as magic_trackpad, Handshake, MagicTrackpad};
use personality_ptp::{self as ptp, Observations, PtpPersonality};
use platform_nrf52840::storage;
use static_cell::StaticCell;
use trouble_host::prelude::*;
use usb_support::Bridge;

use crate::{DEVICE_STATE, LINK, STRATEGY};
use radio::{Ble, Radio};
use session::{Session, Stored};

const CONNECTIONS_MAX: usize = 1;
/// Counts the signaling and ATT channels.
const L2CAP_CHANNELS_MAX: usize = 2;

type Server = AttributeServer<
    'static,
    CriticalSectionRawMutex,
    DefaultPacketPool,
    MAX_ATTRIBUTES,
    CONNECTIONS_MAX,
>;
type BleStack = Stack<'static, Ble, DefaultPacketPool>;
type Resources = HostResources<DefaultPacketPool, CONNECTIONS_MAX, L2CAP_CHANNELS_MAX>;

static INPUT: InputQueue = InputQueue::new();
static DISCONNECT: Signal<CriticalSectionRawMutex, ()> = Signal::new();
static OBSERVATIONS: Observations = Observations::new();
static HANDSHAKE: Handshake = Handshake::new();

/// What this boot asks of Bluetooth.
pub struct Request {
    pub pad: &'static PadInfo,
    pub pairing: bool,
    /// Holds the 32 MHz crystal on for a USB console.
    pub keep_usb_clock: bool,
}

/// Drops the link to test reconnecting, because the host then returns.
pub fn request_disconnect() {
    DISCONNECT.signal(());
}

/// Runs the touchpad over Bluetooth until the personality ends. Call once.
pub async fn run(spawner: &Spawner, parts: Radio, request: Request) -> Outcome {
    let (controller, flash) = radio::start(spawner, parts, request.keep_usb_clock).await;
    let mut bonds = Bonds::new(flash);
    let stored = bonds.load().await;
    // panic if called twice because these cells hold one stack and table
    static RESOURCES: StaticCell<Resources> = StaticCell::new();
    static STACK: StaticCell<BleStack> = StaticCell::new();
    let stack = STACK.init(
        trouble_host::new(controller, RESOURCES.init(HostResources::new()))
            .set_random_address(radio::static_random_address())
            .set_io_capabilities(IoCapabilities::NoInputNoOutput)
            .build(),
    );
    restore_bond(stack, stored.as_ref());
    let stored = Stored {
        bonds,
        stored,
        pairing_requested: request.pairing,
    };
    match is_mac_trackpad() {
        true => run_magic_trackpad(stack, request.pad, stored).await,
        false => run_touchpad(stack, request.pad, stored).await,
    }
}

fn restore_bond(stack: &BleStack, stored: Option<&ble_hid::Stored>) {
    let Some(stored) = stored else { return };
    let note = match stored.subscriptions {
        Some(_) => "",
        None => " (no saved subscriptions)",
    };
    log::info!("ble: bonded to {:?}{note}", stored.bond.identity.addr);
    if let Err(e) = stack.add_bond_information(stored.bond.clone()) {
        log::warn!("ble: restoring the bond failed: {:?}", e);
    }
}

/// Bluetooth cannot probe the host first, so the last USB host decides.
fn is_mac_trackpad() -> bool {
    let remembered = storage::read_remembered_host();
    log::info!("ble: remembered host {:?}", remembered);
    match STRATEGY {
        Strategy::Fixed(variant) => variant == Variant::MacTrackpad,
        Strategy::Auto { mac_trackpad } => mac_trackpad && remembered == Some(HostOs::MacOs),
    }
}

async fn new_table() -> (Table, &'static mut TableMemory) {
    static MEMORY: StaticCell<TableMemory> = StaticCell::new();
    let mut table = Table::new();
    if let Err(e) = add_gap(&mut table) {
        radio::fail("GAP service", e).await;
    }
    (table, MEMORY.init(TableMemory::new()))
}

fn new_server(table: Table) -> &'static Server {
    static SERVER: StaticCell<Server> = StaticCell::new();
    SERVER.init(Server::new(table))
}

fn bridge(pad: &'static PadInfo) -> Bridge<'static> {
    Bridge {
        link: &LINK,
        pad,
        device: &DEVICE_STATE,
    }
}

async fn run_touchpad(stack: &'static BleStack, pad: &'static PadInfo, stored: Stored) -> Outcome {
    let (mut table, memory) = new_table().await;
    static HID: StaticCell<Hid> = StaticCell::new();
    let hid = match Hid::precision_touchpad(&mut table, pad, memory) {
        Ok(hid) => HID.init(hid),
        Err(e) => radio::fail("HID service", e).await,
    };
    let server = new_server(table);
    let sink = || GattSink::new(&INPUT, &DEVICE_STATE);
    let mouse_keyboard = sink().with_mouse_keyboard_ids(hid.mouse_keyboard_ids());
    // detect no Mac here because the user paired this host
    let options = ptp::Options {
        host: HostOs::Unknown,
        detect_mac_after_ms: None,
        pairing_gesture: true,
    };
    let personality =
        PtpPersonality::new(sink(), mouse_keyboard, bridge(pad), &OBSERVATIONS, options);
    let requests = ptp::Requests::new(&LINK, pad, &OBSERVATIONS);
    let session = Session::new(hid, PtpReports::new(requests, pad), stored);
    session::serve(stack, server, session, personality.run()).await
}

async fn run_magic_trackpad(
    stack: &'static BleStack,
    pad: &'static PadInfo,
    stored: Stored,
) -> Outcome {
    let (mut table, memory) = new_table().await;
    static HID: StaticCell<Hid> = StaticCell::new();
    let hid = match Hid::magic_trackpad(&mut table, memory) {
        Ok(hid) => HID.init(hid),
        Err(e) => radio::fail("HID service", e).await,
    };
    let server = new_server(table);
    // stay a trackpad even if the Mac asks for features late
    let options = magic_trackpad::Options {
        give_up_after_ms: None,
        pairing_gesture: true,
    };
    let sink = GattSink::new(&INPUT, &DEVICE_STATE);
    let personality = MagicTrackpad::new(sink, bridge(pad), &HANDSHAKE, options);
    let requests = magic_trackpad::Requests::new(magic_trackpad::surface(pad), &HANDSHAKE);
    let session = Session::new(hid, MagicTrackpadReports(requests), stored);
    session::serve(stack, server, session, personality.run()).await
}

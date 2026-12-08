//! Advertises, and keeps the pairing window and the stored bond across connections.

use ble_hid::{Attributes, Bonds, DEVICE_NAME, Hid, Reports, Subscriptions, advertisement};
use bridge_core::Outcome;
use embassy_futures::select::{Either, Either3, select, select3};
use embassy_time::{Duration, Instant, Timer};
use trouble_host::prelude::*;

use super::radio::{Ble, Flash};
use super::{BleStack, Server, connection, led};
use crate::DEVICE_STATE;

const ADVERTISE_RETRY: Duration = Duration::from_secs(1);
/// Ends a requested pairing window; without a bond the board stays pairable.
const PAIRING_WINDOW: Duration = Duration::from_secs(120);

type BleConnection = GattConnection<'static, 'static, DefaultPacketPool>;

/// What was in flash at boot, and what the user asked for.
pub struct Stored {
    pub bonds: Bonds<Flash>,
    pub stored: Option<ble_hid::Stored>,
    pub pairing_requested: bool,
}

pub struct Session<R: Reports> {
    pub attributes: Attributes<'static, R>,
    pub bonds: Bonds<Flash>,
    pub bonded: Option<BondInformation>,
    pub subscriptions: Option<Subscriptions>,
    pairing_until: Option<Instant>,
}

impl<R: Reports> Session<R> {
    pub fn new(hid: &'static Hid, reports: R, stored: Stored) -> Self {
        let (bonded, subscriptions) = match stored.stored {
            Some(found) => (Some(found.bond), found.subscriptions),
            None => (None, None),
        };
        let pairing = stored.pairing_requested || bonded.is_none();
        let mut session = Self {
            attributes: Attributes {
                hid,
                reports,
                device: &DEVICE_STATE,
            },
            bonds: stored.bonds,
            bonded,
            subscriptions,
            pairing_until: None,
        };
        if pairing {
            session.start_pairing();
        }
        session
    }

    fn start_pairing(&mut self) {
        log::info!(
            "ble: pairing mode; pair \"{}\" from the host's Bluetooth settings",
            DEVICE_NAME
        );
        let bonded = self.bonded.is_some();
        self.pairing_until = bonded.then(|| Instant::now() + PAIRING_WINDOW);
        led::set_pairing(true);
    }

    pub fn stop_pairing(&mut self) {
        self.pairing_until = None;
        led::set_pairing(false);
    }

    /// Returns whether a new host may pair now, closing an expired window.
    pub fn pairing(&mut self) -> bool {
        if self.pairing_until.is_some_and(|t| Instant::now() >= t) {
            log::info!("ble: pairing window closed");
            self.stop_pairing();
        }
        led::is_pairing()
    }

    /// Waits for a host; returns nothing when the pairing window closes first.
    async fn advertise(
        &mut self,
        peripheral: &mut Peripheral<'static, Ble, DefaultPacketPool>,
        server: &'static Server,
    ) -> Result<Option<BleConnection>, BleHostError<nrf_sdc::Error>> {
        let pairing = self.pairing();
        let data = advertisement(pairing);
        let advertisement = Advertisement::ConnectableScannableUndirected {
            adv_data: &data,
            scan_data: &[],
        };
        let advertiser = peripheral
            .advertise(&Default::default(), advertisement)
            .await?;
        let note = if pairing { " (pairable)" } else { "" };
        log::info!("ble: advertising{note}");
        let accepted = match self.pairing_until {
            Some(until) => match select(advertiser.accept(), Timer::at(until)).await {
                Either::First(accepted) => accepted?,
                Either::Second(()) => return Ok(None),
            },
            None => advertiser.accept().await?,
        };
        let connection = accepted.with_attribute_server(server)?;
        log::info!("ble: connected to {:?}", connection.raw().peer_address());
        Ok(Some(connection))
    }
}

async fn run_host(stack: &'static BleStack) -> ! {
    let mut runner = stack.runner();
    loop {
        if let Err(e) = runner.run().await {
            log::error!("ble: host stopped: {:?}", e);
        }
    }
}

async fn run_links<R: Reports>(
    stack: &'static BleStack,
    server: &'static Server,
    mut session: Session<R>,
) -> ! {
    let mut peripheral = stack.peripheral();
    loop {
        match session.advertise(&mut peripheral, server).await {
            Ok(Some(connection)) => {
                let peer = connection::Peer {
                    stack,
                    server,
                    connection: &connection,
                };
                connection::serve(&mut session, &peer).await;
            }
            Ok(None) => {}
            Err(e) => {
                log::error!("ble: advertising failed: {:?}", e);
                Timer::after(ADVERTISE_RETRY).await;
            }
        }
    }
}

/// Runs the stack, connections and personality until the last ends.
pub async fn serve<R: Reports>(
    stack: &'static BleStack,
    server: &'static Server,
    session: Session<R>,
    personality: impl Future<Output = Outcome>,
) -> Outcome {
    let links = run_links(stack, server, session);
    match select3(run_host(stack), links, personality).await {
        Either3::First(never) => never,
        Either3::Second(never) => never,
        Either3::Third(outcome) => outcome,
    }
}

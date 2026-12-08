//! Serves one connection until the host leaves.

use ble_hid::{InputReport, Reports, Subscriptions, WriteReply};
use embassy_futures::select::{Either, select};
use embassy_time::{Duration, Instant, Timer};
use trouble_host::prelude::*;

use super::radio::Ble;
use super::session::Session;
use super::{BleStack, DISCONNECT, INPUT, Server};
use crate::DEVICE_STATE;

/// Gives a host this long to encrypt with the stored bond.
const BONDED_ENCRYPTION_DEADLINE: Duration = Duration::from_secs(10);
/// Delays after the last write, so a burst costs one erase.
const SUBSCRIPTIONS_SAVE_DELAY: Duration = Duration::from_secs(1);
/// 15 ms for both limits, which Apple, Windows and Linux accept.
const CONNECTION_PARAMS: RequestedConnParams = RequestedConnParams {
    min_connection_interval: Duration::from_micros(15_000),
    max_connection_interval: Duration::from_micros(15_000),
    max_latency: 0,
    min_event_length: Duration::from_secs(0),
    max_event_length: Duration::from_secs(0),
    supervision_timeout: Duration::from_secs(4),
};

pub struct Peer<'a> {
    pub stack: &'static BleStack,
    pub server: &'static Server,
    pub connection: &'a GattConnection<'static, 'static, DefaultPacketPool>,
}

struct State {
    /// Allows a new bond on this connection.
    pairing: bool,
    /// Allows input reports: the link is encrypted with a bond.
    secured: bool,
    encryption_deadline: Option<Instant>,
    save_subscriptions_at: Option<Instant>,
}

impl State {
    async fn timer(&self) {
        let deadlines = self.encryption_deadline.into_iter();
        match deadlines.chain(self.save_subscriptions_at).min() {
            Some(at) => Timer::at(at).await,
            None => core::future::pending().await,
        }
    }
}

pub async fn serve<R: Reports>(session: &mut Session<R>, peer: &Peer<'_>) {
    let pairing = session.pairing();
    if let Err(e) = peer.connection.raw().set_bondable(pairing) {
        log::warn!("ble: set_bondable: {:?}", e);
    }
    let mut state = State {
        pairing,
        secured: false,
        encryption_deadline: (!pairing).then(|| Instant::now() + BONDED_ENCRYPTION_DEADLINE),
        save_subscriptions_at: None,
    };
    DISCONNECT.reset();
    loop {
        let host = select(peer.connection.next(), INPUT.receive());
        let local = select(state.timer(), DISCONNECT.wait());
        match select(host, local).await {
            Either::First(Either::First(GattConnectionEvent::Disconnected { reason })) => {
                log::info!("ble: disconnected: {:?}", reason);
                break;
            }
            Either::First(Either::First(event)) => session.on_event(peer, &mut state, event).await,
            Either::First(Either::Second(report)) => {
                if state.secured {
                    session.notify(peer, &report).await;
                }
            }
            Either::Second(Either::First(())) => session.on_timer(peer, &mut state).await,
            Either::Second(Either::Second(())) => {
                log::info!("ble: disconnecting on request");
                peer.connection.raw().disconnect();
            }
        }
    }
    if state.save_subscriptions_at.is_some() {
        session.save_subscriptions(peer).await;
    }
    DEVICE_STATE.set_suspended(false);
    DEVICE_STATE.set_link_up(false);
}

impl<R: Reports> Session<R> {
    async fn on_event(
        &mut self,
        peer: &Peer<'_>,
        state: &mut State,
        event: GattConnectionEvent<'static, 'static, DefaultPacketPool>,
    ) {
        match event {
            GattConnectionEvent::Encrypted {
                security_level,
                bond,
            } => {
                let kind = if bond.is_some() { "bonded" } else { "new" };
                log::info!("ble: encrypted ({:?}, {kind})", security_level);
                if bond.is_some() {
                    self.restore_subscriptions(peer);
                    link_up(peer, state).await;
                }
            }
            GattConnectionEvent::PairingComplete {
                security_level,
                bond,
            } => {
                if !state.pairing {
                    log::warn!("ble: refusing a new pairing outside pairing mode");
                    peer.connection.raw().disconnect();
                    return;
                }
                log::info!("ble: paired ({:?})", security_level);
                if let Some(bond) = bond {
                    self.store_bond(peer.stack, bond).await;
                }
                self.stop_pairing();
                link_up(peer, state).await;
            }
            GattConnectionEvent::PairingFailed(e) => log::warn!("ble: pairing failed: {:?}", e),
            GattConnectionEvent::ConnectionParamsUpdated {
                conn_interval,
                peripheral_latency,
                supervision_timeout,
            } => log::info!(
                "ble: interval {} us, latency {}, timeout {} ms",
                conn_interval.as_micros(),
                peripheral_latency,
                supervision_timeout.as_millis()
            ),
            GattConnectionEvent::Gatt { event } => {
                if self.answer(peer, event).await && state.secured {
                    state.save_subscriptions_at = Some(Instant::now() + SUBSCRIPTIONS_SAVE_DELAY);
                }
            }
            _ => {}
        }
    }

    async fn on_timer(&mut self, peer: &Peer<'_>, state: &mut State) {
        let now = Instant::now();
        if state.encryption_deadline.is_some_and(|t| now >= t) {
            log::warn!("ble: host did not encrypt with the stored bond; disconnecting");
            peer.connection.raw().disconnect();
            state.encryption_deadline = None;
        }
        if state.save_subscriptions_at.is_some_and(|t| now >= t) {
            state.save_subscriptions_at = None;
            self.save_subscriptions(peer).await;
        }
    }

    /// Answers a read or write; true means a write, which may subscribe.
    async fn answer(
        &mut self,
        peer: &Peer<'_>,
        event: GattEvent<'static, 'static, DefaultPacketPool>,
    ) -> bool {
        let is_write = matches!(event, GattEvent::Write(_));
        let reply = match event {
            GattEvent::Read(read) => {
                match self.attributes.read(peer.server.table(), read.handle()) {
                    true => read.accept(),
                    false => read.reject(AttErrorCode::UNLIKELY_ERROR),
                }
            }
            GattEvent::Write(write) => {
                let handle = write.handle();
                let attributes = &mut self.attributes;
                match write.with_data(|offset, data| attributes.write(handle, offset, data)) {
                    WriteReply::Store => write.accept(),
                    WriteReply::Discard => write.accept_unprocessed(),
                    WriteReply::Reject => write.reject(AttErrorCode::WRITE_REQUEST_REJECTED),
                }
            }
            GattEvent::Other(other) => other.accept(),
            GattEvent::NotAllowed(refused) => refused.accept(),
        };
        match reply {
            Ok(reply) => reply.send().await,
            Err(e) => log::warn!("ble: GATT reply: {:?}", e),
        }
        is_write
    }

    async fn notify(&self, peer: &Peer<'_>, report: &InputReport) {
        let Some((&id, payload)) = report.split_first() else {
            return;
        };
        let Some(characteristic) = self.attributes.hid.input(id) else {
            return;
        };
        let sent = characteristic.notify_raw(peer.connection, payload, false);
        if let Err(e) = sent.await {
            let (len, mtu) = (payload.len(), peer.connection.raw().att_mtu());
            log::warn!("ble: report {id} ({len} bytes, ATT MTU {mtu}) not sent: {e:?}");
        }
    }

    fn restore_subscriptions(&self, peer: &Peer<'_>) {
        let Some(saved) = &self.subscriptions else {
            return;
        };
        match ClientAttTableView::try_from_raw(saved) {
            Ok(view) => peer
                .server
                .set_client_att_table(peer.connection.raw(), &view),
            Err(e) => log::warn!("ble: saved subscriptions unreadable: {:?}", e),
        }
    }

    async fn save_subscriptions(&mut self, peer: &Peer<'_>) {
        let table = peer.server.get_client_att_table(peer.connection.raw());
        let (Some(bond), Some(table)) = (&self.bonded, table) else {
            return;
        };
        let Ok(current) = Subscriptions::from_slice(table.raw()) else {
            log::warn!("ble: subscriptions too large to save");
            return;
        };
        if self.subscriptions.as_ref() == Some(&current) {
            return;
        }
        match self.bonds.save(bond, Some(&current)).await {
            Ok(()) => {
                log::info!("ble: subscriptions saved");
                self.subscriptions = Some(current);
            }
            Err(e) => log::error!("ble: saving the subscriptions failed: {:?}", e),
        }
    }

    async fn store_bond(&mut self, stack: &BleStack, bond: BondInformation) {
        let old = self.bonded.take();
        if let Some(old) = old.filter(|old| old.identity != bond.identity) {
            // ignore a bond the stack no longer holds
            let _ = stack.remove_bond_information(old.identity);
        }
        self.subscriptions = None;
        match self.bonds.save(&bond, None).await {
            Ok(()) => log::info!("ble: bond with {:?} saved", bond.identity.addr),
            Err(e) => log::error!("ble: saving the bond failed: {:?}", e),
        }
        self.bonded = Some(bond);
    }
}

/// Opens the link to the personality's reports.
async fn link_up(peer: &Peer<'_>, state: &mut State) {
    state.secured = true;
    state.encryption_deadline = None;
    // ask for a larger MTU because TrouBLE truncates long reports without it
    let raw = peer.connection.raw();
    if let Err(e) = GattClient::<Ble, DefaultPacketPool, 1>::new(peer.stack, raw).await {
        log::warn!("ble: MTU exchange failed: {:?}", e);
    }
    log::info!("ble: ATT MTU {}", raw.att_mtu());
    // drop reports that an earlier connection left queued
    INPUT.clear();
    DEVICE_STATE.set_link_up(true);
    if let Err(e) = raw
        .update_connection_params(peer.stack, &CONNECTION_PARAMS)
        .await
    {
        log::warn!("ble: connection parameter request failed: {:?}", e);
    }
}

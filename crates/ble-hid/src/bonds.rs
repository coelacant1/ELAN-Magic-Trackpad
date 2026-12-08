//! One bonded host and its notification subscriptions, in the flash page at 0x000F2000.
//!
//! The page is in the Adafruit bootloader's area for application data, next to the remembered
//! host (0x000F3000). A UF2 file never writes there. The board writes the page through the
//! radio's flash timeslots. They keep the radio's timing while a page erase stalls the CPU.
//!
//! A bonded host doesn't subscribe again when it reconnects, because the subscriptions are
//! part of the bond. If the device didn't store them, it would send that host nothing after a
//! power cycle.
//!
//! | Offset | Bond record, 48 bytes |
//! |---|---|
//! | 0 | magic 0xB0DE7C0E |
//! | 4 | address kind |
//! | 5 | address, 6 bytes |
//! | 11 | long term key, 16 bytes |
//! | 27 | identity resolving key, 16 bytes, zero for none |
//! | 43 | security level |
//! | 44 | checksum, then 0xFF |
//!
//! The subscriptions follow: magic 0x5C0BCCCD, a length byte and TrouBLE's client attribute
//! table. A checksum ends the table's space.

use embedded_storage_async::nor_flash::NorFlash;
use trouble_host::config::CLIENT_ATT_TABLE_SIZE;
use trouble_host::prelude::*;

const BOND_RECORD_ADDRESS: u32 = 0x000F_2000;
const PAGE_SIZE: u32 = 4096;
const MAGIC: u32 = 0xB0DE_7C0E;
const RECORD_LEN: usize = 48;
const KIND: usize = 4;
const ADDRESS: usize = 5;
const LTK: usize = 11;
const IRK: usize = 27;
const SECURITY: usize = 43;
const CHECKSUM: usize = 44;
const SUBSCRIPTIONS_MAGIC: u32 = 0x5C0B_CCCD;
const SUBSCRIPTIONS_LEN: usize = (4 + 1 + CLIENT_ATT_TABLE_SIZE + 1).next_multiple_of(4);
const SUBSCRIPTIONS_TABLE: usize = 5;
const SUBSCRIPTIONS_CHECKSUM: usize = SUBSCRIPTIONS_TABLE + CLIENT_ATT_TABLE_SIZE;
const STORED_LEN: usize = RECORD_LEN + SUBSCRIPTIONS_LEN;

/// The host's subscriptions, as TrouBLE serializes them.
pub type Subscriptions = heapless::Vec<u8, CLIENT_ATT_TABLE_SIZE>;

pub struct Stored {
    pub bond: BondInformation,
    pub subscriptions: Option<Subscriptions>,
}

/// Aligns to a word because the radio flash driver reads words.
#[repr(C, align(4))]
struct Words([u8; STORED_LEN]);

pub struct Bonds<F: NorFlash> {
    flash: F,
}

impl<F: NorFlash> Bonds<F> {
    pub fn new(flash: F) -> Self {
        Self { flash }
    }

    /// Returns nothing without a valid, readable bond.
    pub async fn load(&mut self) -> Option<Stored> {
        let mut words = Words([0; STORED_LEN]);
        if let Err(e) = self.flash.read(BOND_RECORD_ADDRESS, &mut words.0).await {
            log::warn!("ble: reading the bond failed: {:?}", e);
            return None;
        }
        let (record, subscriptions) = words.0.split_at(RECORD_LEN);
        Some(Stored {
            bond: decode(record.try_into().ok()?)?,
            subscriptions: decode_subscriptions(subscriptions),
        })
    }

    /// Replaces the stored bond and subscriptions.
    pub async fn save(
        &mut self,
        bond: &BondInformation,
        subscriptions: Option<&Subscriptions>,
    ) -> Result<(), F::Error> {
        let mut words = Words([0xFF; STORED_LEN]);
        words.0[..RECORD_LEN].copy_from_slice(&encode(bond));
        if let Some(subscriptions) = subscriptions {
            words.0[RECORD_LEN..].copy_from_slice(&encode_subscriptions(subscriptions));
        }
        let end = BOND_RECORD_ADDRESS + PAGE_SIZE;
        self.flash.erase(BOND_RECORD_ADDRESS, end).await?;
        self.flash.write(BOND_RECORD_ADDRESS, &words.0).await
    }
}

fn checksum(data: &[u8]) -> u8 {
    data.iter()
        .fold(0u8, |sum, &byte| sum.rotate_left(1) ^ byte)
}

fn encode_subscriptions(subscriptions: &Subscriptions) -> [u8; SUBSCRIPTIONS_LEN] {
    let mut record = [0xFF; SUBSCRIPTIONS_LEN];
    record[..4].copy_from_slice(&SUBSCRIPTIONS_MAGIC.to_le_bytes());
    record[4] = subscriptions.len() as u8;
    record[SUBSCRIPTIONS_TABLE..][..subscriptions.len()].copy_from_slice(subscriptions);
    record[SUBSCRIPTIONS_CHECKSUM] = checksum(&record[..SUBSCRIPTIONS_CHECKSUM]);
    record
}

fn decode_subscriptions(record: &[u8]) -> Option<Subscriptions> {
    let sum = checksum(record.get(..SUBSCRIPTIONS_CHECKSUM)?);
    if record[..4] != SUBSCRIPTIONS_MAGIC.to_le_bytes() || record[SUBSCRIPTIONS_CHECKSUM] != sum {
        return None;
    }
    let table = &record[SUBSCRIPTIONS_TABLE..SUBSCRIPTIONS_CHECKSUM];
    Subscriptions::from_slice(table.get(..usize::from(record[4]))?).ok()
}

fn encode(bond: &BondInformation) -> [u8; RECORD_LEN] {
    let mut record = [0xFF; RECORD_LEN];
    record[..KIND].copy_from_slice(&MAGIC.to_le_bytes());
    record[KIND] = bond.identity.addr.kind.into_inner();
    record[ADDRESS..LTK].copy_from_slice(bond.identity.addr.addr.raw());
    record[LTK..IRK].copy_from_slice(&bond.ltk.0.to_le_bytes());
    let irk = bond.identity.irk.map_or(0, |key| key.0.get());
    record[IRK..SECURITY].copy_from_slice(&irk.to_le_bytes());
    record[SECURITY] = match bond.security_level {
        SecurityLevel::NoEncryption => 0,
        SecurityLevel::Encrypted => 1,
        SecurityLevel::EncryptedAuthenticated => 2,
    };
    record[CHECKSUM] = checksum(&record[..CHECKSUM]);
    record
}

fn decode(record: &[u8; RECORD_LEN]) -> Option<BondInformation> {
    if record[..KIND] != MAGIC.to_le_bytes() || record[CHECKSUM] != checksum(&record[..CHECKSUM]) {
        return None;
    }
    let address: [u8; LTK - ADDRESS] = record[ADDRESS..LTK].try_into().ok()?;
    let ltk = u128::from_le_bytes(record[LTK..IRK].try_into().ok()?);
    let irk = u128::from_le_bytes(record[IRK..SECURITY].try_into().ok()?);
    let security_level = match record[SECURITY] {
        2 => SecurityLevel::EncryptedAuthenticated,
        1 => SecurityLevel::Encrypted,
        _ => SecurityLevel::NoEncryption,
    };
    let identity = Identity {
        addr: Address {
            kind: AddrKind::new(record[KIND]),
            addr: BdAddr::new(address),
        },
        irk: IdentityResolvingKey::new(irk),
    };
    Some(BondInformation::new(
        identity,
        LongTermKey(ltk),
        security_level,
        true,
    ))
}

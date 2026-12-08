//! The bond page on a simulated flash, and the input queue.

use ble_hid::{Bonds, GattSink, InputQueue, Subscriptions};
use bridge_core::ReportSink;
// link the critical section that the queue takes
use critical_section as _;
use embassy_futures::block_on;
use embedded_storage_async::nor_flash::{
    ErrorType, NorFlash, NorFlashError, NorFlashErrorKind, ReadNorFlash,
};
use trouble_host::prelude::*;
use usb_support::DeviceState;

const PAGE: u32 = 0x000F_2000;
const PAGE_LEN: usize = 4096;

#[derive(Debug)]
struct Failure;

impl NorFlashError for Failure {
    fn kind(&self) -> NorFlashErrorKind {
        NorFlashErrorKind::Other
    }
}

/// One flash page that refuses writes from unaligned memory.
struct Flash<'a>(&'a mut [u8; PAGE_LEN]);

impl ErrorType for Flash<'_> {
    type Error = Failure;
}

impl ReadNorFlash for Flash<'_> {
    const READ_SIZE: usize = 1;

    async fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Failure> {
        let start = (offset - PAGE) as usize;
        bytes.copy_from_slice(&self.0[start..start + bytes.len()]);
        Ok(())
    }

    fn capacity(&self) -> usize {
        PAGE_LEN
    }
}

impl NorFlash for Flash<'_> {
    const WRITE_SIZE: usize = 4;
    const ERASE_SIZE: usize = PAGE_LEN;

    async fn erase(&mut self, from: u32, to: u32) -> Result<(), Failure> {
        assert_eq!((from, to), (PAGE, PAGE + PAGE_LEN as u32));
        self.0.fill(0xFF);
        Ok(())
    }

    async fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Failure> {
        if !bytes.as_ptr().addr().is_multiple_of(4) || !bytes.len().is_multiple_of(4) {
            return Err(Failure);
        }
        let start = (offset - PAGE) as usize;
        self.0[start..start + bytes.len()].copy_from_slice(bytes);
        Ok(())
    }
}

fn bond() -> BondInformation {
    let identity = Identity {
        addr: Address {
            kind: AddrKind::new(1),
            addr: BdAddr::new([1, 2, 3, 4, 5, 0xC6]),
        },
        irk: IdentityResolvingKey::new(0x0102),
    };
    let ltk = LongTermKey(0x0A0B);
    BondInformation::new(identity, ltk, SecurityLevel::Encrypted, true)
}

#[test]
fn a_saved_bond_loads_with_its_subscriptions() {
    let mut page = [0xFF; PAGE_LEN];
    let mut bonds = Bonds::new(Flash(&mut page));
    assert!(block_on(bonds.load()).is_none());

    block_on(bonds.save(&bond(), None)).unwrap();
    let stored = block_on(bonds.load()).unwrap();
    assert_eq!(stored.bond, bond());
    assert!(stored.subscriptions.is_none());

    let subscriptions = Subscriptions::from_slice(&[9, 8, 7]).unwrap();
    block_on(bonds.save(&bond(), Some(&subscriptions))).unwrap();
    let stored = block_on(bonds.load()).unwrap();
    assert_eq!(stored.subscriptions, Some(subscriptions));

    assert_eq!(page[..11], [0x0E, 0x7C, 0xDE, 0xB0, 1, 1, 2, 3, 4, 5, 0xC6]);
    assert_eq!(page[11..14], [0x0B, 0x0A, 0]);
    assert_eq!((page[27], page[28], page[43]), (0x02, 0x01, 1));
    assert_eq!(page[48..56], [0xCD, 0xCC, 0x0B, 0x5C, 3, 9, 8, 7]);
}

#[test]
fn a_damaged_record_is_no_bond() {
    let mut page = [0xFF; PAGE_LEN];
    block_on(Bonds::new(Flash(&mut page)).save(&bond(), None)).unwrap();
    page[20] ^= 1;
    assert!(block_on(Bonds::new(Flash(&mut page)).load()).is_none());
}

#[test]
fn the_sink_takes_reports_only_for_an_awake_host() {
    let queue = InputQueue::new();
    let device = DeviceState::new();
    let mut sink = GattSink::new(&queue, &device).with_mouse_keyboard_ids(Some((0x20, 0x21)));
    assert!(!block_on(sink.send(&[1, 2])));

    device.set_link_up(true);
    for report in [[1, 10], [2, 20], [4, 40]] {
        assert!(block_on(sink.send(&report)));
    }
    for expected in [[0x20, 10], [0x21, 20], [4, 40]] {
        assert_eq!(queue.try_receive().unwrap()[..], expected);
    }

    assert!(!block_on(sink.send(&[0; 129])));
    device.set_suspended(true);
    assert!(!block_on(sink.send(&[1, 2])));
    assert!(queue.is_empty());
}

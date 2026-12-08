//! The remembered host, in the last 4 KB flash sector.
//!
//! The board's `memory.x` keeps that sector outside the program image. The record is magic (u32,
//! little endian), host code, inverted host code. It is rewritten only on a change, because erase
//! and program take about 50 ms with interrupts off (USB answers NAK meanwhile).

use bridge_core::HostOs;
use embassy_rp::Peri;
use embassy_rp::flash::{Blocking, Flash};
use embassy_rp::peripherals::FLASH;
use static_cell::StaticCell;

const FLASH_SIZE: usize = 2 * 1024 * 1024;
const SECTOR_SIZE: u32 = 4096;
const PAGE_SIZE: usize = 256;
const HOST_RECORD_OFFSET: u32 = FLASH_SIZE as u32 - SECTOR_SIZE;
const HOST_RECORD_MAGIC: u32 = 0xDE11_7C0E;
const HOST_RECORD_LEN: usize = 6;
const ERASED: u8 = 0xFF;
const UNIQUE_ID_LEN: usize = 8;
const SERIAL_LEN: usize = 2 * UNIQUE_ID_LEN;
const HEX_DIGITS: &[u8; 16] = b"0123456789ABCDEF";

pub struct Storage {
    flash: Flash<'static, FLASH, Blocking, FLASH_SIZE>,
}

impl Storage {
    pub fn new(flash: Peri<'static, FLASH>) -> Self {
        Self {
            flash: Flash::new_blocking(flash),
        }
    }

    /// Returns the flash chip's unique ID in hex. Call once.
    pub fn unique_serial(&mut self) -> &'static str {
        static SERIAL: StaticCell<[u8; SERIAL_LEN]> = StaticCell::new();
        let mut id = [0u8; UNIQUE_ID_LEN];
        if let Err(e) = self.flash.blocking_unique_id(&mut id) {
            log::warn!("storage: no unique ID: {:?}", e);
        }
        let out = SERIAL.init([0; SERIAL_LEN]);
        for (pair, byte) in out.as_chunks_mut::<2>().0.iter_mut().zip(id) {
            pair[0] = HEX_DIGITS[usize::from(byte >> 4)];
            pair[1] = HEX_DIGITS[usize::from(byte & 0xF)];
        }
        core::str::from_utf8(out).unwrap_or("0")
    }

    pub fn remembered_host(&mut self) -> Option<HostOs> {
        let mut record = [0u8; HOST_RECORD_LEN];
        if let Err(e) = self.flash.blocking_read(HOST_RECORD_OFFSET, &mut record) {
            log::warn!("storage: read failed: {:?}", e);
            return None;
        }
        let [m0, m1, m2, m3, host, host_inverted] = record;
        if u32::from_le_bytes([m0, m1, m2, m3]) != HOST_RECORD_MAGIC || host != !host_inverted {
            return None;
        }
        HostOs::try_from(host).ok()
    }

    pub fn remember_host(&mut self, host: HostOs) {
        if self.remembered_host() == Some(host) {
            return;
        }
        let [m0, m1, m2, m3] = HOST_RECORD_MAGIC.to_le_bytes();
        let code = u8::from(host);
        let mut page = [ERASED; PAGE_SIZE];
        page[..HOST_RECORD_LEN].copy_from_slice(&[m0, m1, m2, m3, code, !code]);
        let end = HOST_RECORD_OFFSET + SECTOR_SIZE;
        let saved = self
            .flash
            .blocking_erase(HOST_RECORD_OFFSET, end)
            .and_then(|()| self.flash.blocking_write(HOST_RECORD_OFFSET, &page));
        match saved {
            Ok(()) => log::info!("storage: remembered host {:?}", host),
            Err(e) => log::warn!("storage: saving host {:?} failed: {:?}", host, e),
        }
    }
}

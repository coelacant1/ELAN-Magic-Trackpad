//! The remembered host, in the last 4 KB flash sector.
//!
//! The board's `memory.x` keeps that sector outside the program image. The record is rewritten
//! only on a change, because erase and program take about 50 ms with interrupts off. Meanwhile
//! USB answers with NAK.

use bridge_core::HostOs;
use bridge_core::storage::{
    HOST_RECORD_LEN, SERIAL_ID_LEN, SERIAL_LEN, host_record, recorded_host, serial_hex,
};
use embassy_rp::Peri;
use embassy_rp::flash::{Blocking, Flash};
use embassy_rp::peripherals::FLASH;
use static_cell::StaticCell;

const FLASH_SIZE: usize = 2 * 1024 * 1024;
const SECTOR_SIZE: u32 = 4096;
const PAGE_SIZE: usize = 256;
const HOST_RECORD_OFFSET: u32 = FLASH_SIZE as u32 - SECTOR_SIZE;
const ERASED: u8 = 0xFF;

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
        let mut id = [0u8; SERIAL_ID_LEN];
        if let Err(e) = self.flash.blocking_unique_id(&mut id) {
            log::warn!("storage: no unique ID: {:?}", e);
        }
        let out = SERIAL.init(serial_hex(id));
        core::str::from_utf8(out).unwrap_or("0")
    }

    pub fn remembered_host(&mut self) -> Option<HostOs> {
        let mut record = [0u8; HOST_RECORD_LEN];
        if let Err(e) = self.flash.blocking_read(HOST_RECORD_OFFSET, &mut record) {
            log::warn!("storage: read failed: {:?}", e);
            return None;
        }
        recorded_host(record)
    }

    pub fn remember_host(&mut self, host: HostOs) {
        if self.remembered_host() == Some(host) {
            return;
        }
        let mut page = [ERASED; PAGE_SIZE];
        page[..HOST_RECORD_LEN].copy_from_slice(&host_record(host));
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

//! The remembered host, in the flash page at 0x000F3000.
//!
//! The page is outside the program image (see the board's `memory.x`). It's in the 40 KB that
//! the Adafruit bootloader keeps below itself for application data. A UF2 file never writes
//! there. The page is rewritten only on a change because erasing is slow. An erase stalls the
//! CPU for up to 85 ms (nRF52840 Product Specification, tERASEPAGE), which USB tolerates as
//! NAKs.

use bridge_core::HostOs;
use bridge_core::storage::{
    HOST_RECORD_LEN, SERIAL_ID_LEN, SERIAL_LEN, host_record, recorded_host, serial_hex,
};
use embassy_nrf::Peri;
use embassy_nrf::nvmc::{Nvmc, PAGE_SIZE};
use embassy_nrf::pac;
use embassy_nrf::peripherals::NVMC;
use embedded_storage::nor_flash::{NorFlash, ReadNorFlash};
use static_cell::StaticCell;

const HOST_RECORD_ADDRESS: u32 = 0x000F_3000;
/// Rounds the record up to whole words.
const HOST_RECORD_WRITE_LEN: usize = HOST_RECORD_LEN.next_multiple_of(4);
const ERASED: u8 = 0xFF;

/// Returns the factory device ID (FICR.DEVICEID) in hex. Call once.
pub fn unique_serial() -> &'static str {
    static SERIAL: StaticCell<[u8; SERIAL_LEN]> = StaticCell::new();
    let low = pac::FICR.deviceid(0).read();
    let high = pac::FICR.deviceid(1).read();
    let id: [u8; SERIAL_ID_LEN] = ((u64::from(high) << 32) | u64::from(low)).to_be_bytes();
    let out = SERIAL.init(serial_hex(id));
    core::str::from_utf8(out).unwrap_or("0")
}

/// Reads mapped flash, because the radio's driver takes the flash controller.
#[cfg(feature = "ble")]
pub fn read_remembered_host() -> Option<HostOs> {
    let mut record = [0u8; HOST_RECORD_LEN];
    for (offset, byte) in record.iter_mut().enumerate() {
        let address = HOST_RECORD_ADDRESS as usize + offset;
        // SAFETY: an address inside on-chip flash, which is always readable
        *byte = unsafe { core::ptr::read_volatile(address as *const u8) };
    }
    recorded_host(record)
}

pub struct Storage {
    flash: Nvmc<'static>,
}

impl Storage {
    pub fn new(nvmc: Peri<'static, NVMC>) -> Self {
        Self {
            flash: Nvmc::new(nvmc),
        }
    }

    pub fn remembered_host(&mut self) -> Option<HostOs> {
        let mut record = [0u8; HOST_RECORD_LEN];
        if let Err(e) = self.flash.read(HOST_RECORD_ADDRESS, &mut record) {
            log::warn!("storage: read failed: {:?}", e);
            return None;
        }
        recorded_host(record)
    }

    pub fn remember_host(&mut self, host: HostOs) {
        if self.remembered_host() == Some(host) {
            return;
        }
        let mut words = [ERASED; HOST_RECORD_WRITE_LEN];
        words[..HOST_RECORD_LEN].copy_from_slice(&host_record(host));
        let end = HOST_RECORD_ADDRESS + PAGE_SIZE as u32;
        let saved = self
            .flash
            .erase(HOST_RECORD_ADDRESS, end)
            .and_then(|()| self.flash.write(HOST_RECORD_ADDRESS, &words));
        match saved {
            Ok(()) => log::info!("storage: remembered host {:?}", host),
            Err(e) => log::warn!("storage: saving host {:?} failed: {:?}", host, e),
        }
    }
}

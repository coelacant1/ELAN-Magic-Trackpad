//! The bytes both platforms keep in flash, and their serial number string.
//!
//! The remembered host is magic (u32, little endian), host code, inverted host code.

use crate::HostOs;

const HOST_RECORD_MAGIC: u32 = 0xDE11_7C0E;
pub const HOST_RECORD_LEN: usize = 6;
pub const SERIAL_ID_LEN: usize = 8;
pub const SERIAL_LEN: usize = 2 * SERIAL_ID_LEN;
const HEX_DIGITS: &[u8; 16] = b"0123456789ABCDEF";

pub fn host_record(host: HostOs) -> [u8; HOST_RECORD_LEN] {
    let [m0, m1, m2, m3] = HOST_RECORD_MAGIC.to_le_bytes();
    let code = u8::from(host);
    [m0, m1, m2, m3, code, !code]
}

/// Returns nothing for erased or damaged bytes.
pub fn recorded_host(record: [u8; HOST_RECORD_LEN]) -> Option<HostOs> {
    let [m0, m1, m2, m3, host, host_inverted] = record;
    if u32::from_le_bytes([m0, m1, m2, m3]) != HOST_RECORD_MAGIC || host != !host_inverted {
        return None;
    }
    HostOs::try_from(host).ok()
}

/// Returns a chip's unique ID as upper case hex digits.
pub fn serial_hex(id: [u8; SERIAL_ID_LEN]) -> [u8; SERIAL_LEN] {
    let mut out = [0; SERIAL_LEN];
    for (pair, byte) in out.as_chunks_mut::<2>().0.iter_mut().zip(id) {
        pair[0] = HEX_DIGITS[usize::from(byte >> 4)];
        pair[1] = HEX_DIGITS[usize::from(byte & 0xF)];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_record_layout_is_stable() {
        let record = host_record(HostOs::MacOs);
        assert_eq!(record, [0x0E, 0x7C, 0x11, 0xDE, 2, 0xFD]);
        assert_eq!(recorded_host(record), Some(HostOs::MacOs));
        assert_eq!(recorded_host([0xFF; HOST_RECORD_LEN]), None, "erased");
        assert_eq!(recorded_host([0x0E, 0x7C, 0x11, 0xDE, 2, 2]), None);
    }

    #[test]
    fn serial_is_upper_case_hex() {
        let id = [0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF];
        assert_eq!(&serial_hex(id), b"0123456789ABCDEF");
    }
}

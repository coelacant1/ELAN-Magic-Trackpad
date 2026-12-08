//! A request that survives a warm reset in a retained register.
//!
//! A 32-bit register holds magic, host code and variant code. An 8-bit register holds
//! `1010 hh vv`: the high nibble 0xA, the host code and the variant code.

use crate::{HostOs, Variant};

const MAGIC: u32 = 0x7C0E_0000;
const MAGIC_MASK: u32 = 0xFFFF_0000;
const HOST_SHIFT: u32 = 8;
const FIELD_MASK: u32 = 0xFF;
const BYTE_MAGIC: u8 = 0xA0;
const BYTE_MAGIC_MASK: u8 = 0xF0;
const BYTE_HOST_SHIFT: u32 = 2;
const BYTE_FIELD_MASK: u8 = 0b11;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BootRequest {
    pub variant: Variant,
    pub host: HostOs,
}

impl BootRequest {
    pub fn encode(self) -> u32 {
        MAGIC | (u32::from(u8::from(self.host)) << HOST_SHIFT) | variant_code(self.variant)
    }

    /// Returns nothing for a register no request was written to.
    pub fn decode(raw: u32) -> Option<Self> {
        if raw & MAGIC_MASK != MAGIC {
            return None;
        }
        let variant = variant_from_code(raw & FIELD_MASK)?;
        let host = ((raw >> HOST_SHIFT) & FIELD_MASK) as u8;
        Some(Self {
            variant,
            host: HostOs::try_from(host).unwrap_or_default(),
        })
    }

    /// Encodes for an 8-bit register.
    pub fn encode_byte(self) -> u8 {
        let host = u8::from(self.host) << BYTE_HOST_SHIFT;
        BYTE_MAGIC | host | variant_code(self.variant) as u8
    }

    /// Returns nothing for a register no request was written to.
    pub fn decode_byte(raw: u8) -> Option<Self> {
        if raw & BYTE_MAGIC_MASK != BYTE_MAGIC {
            return None;
        }
        let variant = variant_from_code(u32::from(raw & BYTE_FIELD_MASK))?;
        let host = (raw >> BYTE_HOST_SHIFT) & BYTE_FIELD_MASK;
        Some(Self {
            variant,
            host: HostOs::try_from(host).unwrap_or_default(),
        })
    }
}

fn variant_code(variant: Variant) -> u32 {
    match variant {
        Variant::WindowsPtp => 1,
        Variant::MacTrackpad => 2,
    }
}

fn variant_from_code(code: u32) -> Option<Variant> {
    match code {
        1 => Some(Variant::WindowsPtp),
        2 => Some(Variant::MacTrackpad),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        for variant in [Variant::WindowsPtp, Variant::MacTrackpad] {
            for host in [HostOs::Unknown, HostOs::Windows, HostOs::MacOs] {
                let request = BootRequest { variant, host };
                assert_eq!(BootRequest::decode(request.encode()), Some(request));
                let byte = request.encode_byte();
                assert_eq!(BootRequest::decode_byte(byte), Some(request));
            }
        }
        assert_eq!(BootRequest::decode(0), None);
        assert_eq!(BootRequest::decode(MAGIC), None, "no variant");
        assert_eq!(BootRequest::decode_byte(0), None);
        assert_eq!(BootRequest::decode_byte(BYTE_MAGIC), None, "no variant");
        assert_eq!(BootRequest::decode_byte(0x57), None, "bootloader magic");
    }
}

//! A request that survives a warm reset in a retained register.

use crate::{HostOs, Variant};

const MAGIC: u32 = 0x7C0E_0000;
const MAGIC_MASK: u32 = 0xFFFF_0000;
const HOST_SHIFT: u32 = 8;
const FIELD_MASK: u32 = 0xFF;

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
            }
        }
        assert_eq!(BootRequest::decode(0), None);
        assert_eq!(BootRequest::decode(MAGIC), None, "no variant");
    }
}

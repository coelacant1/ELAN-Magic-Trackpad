//! UF2 block format: <https://github.com/microsoft/uf2> (README, "File format").

use std::collections::BTreeMap;

use crate::elf::Segment;

pub const BLOCK_LEN: usize = 512;
const PAYLOAD_LEN: usize = 256;
/// CFG_UF2_FAMILY_APP_ID in Adafruit_nRF52_Bootloader src/usb/uf2/uf2cfg.h.
pub const FAMILY_NRF52840: u32 = 0xADA5_2840;

const MAGIC_START_0: u32 = 0x0A32_4655;
const MAGIC_START_1: u32 = 0x9E5D_5157;
const MAGIC_END: u32 = 0x0AB1_6F30;
const FLAG_FAMILY_ID_PRESENT: u32 = 0x0000_2000;
const DATA_OFFSET: usize = 32;
const ERASED: u8 = 0xFF;

struct Position {
    number: u32,
    count: u32,
    family_id: u32,
}

/// Emits one block per 256-byte-aligned chunk a segment touches. Bytes no segment covers
/// stay erased. Segments must not wrap the address space.
pub fn from_segments(segments: &[Segment], family_id: u32) -> Vec<u8> {
    let mut chunks: BTreeMap<u32, [u8; PAYLOAD_LEN]> = BTreeMap::new();
    for segment in segments {
        for (address, &byte) in (segment.address..).zip(&segment.data) {
            let offset = address % PAYLOAD_LEN as u32;
            let chunk = chunks
                .entry(address - offset)
                .or_insert([ERASED; PAYLOAD_LEN]);
            chunk[offset as usize] = byte;
        }
    }
    let count = chunks.len() as u32;
    let numbered = (0..count).zip(&chunks);
    let blocks = numbered.map(|(number, (&address, payload))| {
        block(
            address,
            payload,
            &Position {
                number,
                count,
                family_id,
            },
        )
    });
    blocks.flatten().collect()
}

fn block(address: u32, payload: &[u8; PAYLOAD_LEN], position: &Position) -> [u8; BLOCK_LEN] {
    let header = [
        MAGIC_START_0,
        MAGIC_START_1,
        FLAG_FAMILY_ID_PRESENT,
        address,
        PAYLOAD_LEN as u32,
        position.number,
        position.count,
        position.family_id,
    ];
    let mut block = [0u8; BLOCK_LEN];
    let (words, _) = block.as_chunks_mut::<4>();
    for (bytes, word) in words.iter_mut().zip(header) {
        bytes.copy_from_slice(&word.to_le_bytes());
    }
    block[DATA_OFFSET..DATA_OFFSET + PAYLOAD_LEN].copy_from_slice(payload);
    block[BLOCK_LEN - 4..].copy_from_slice(&MAGIC_END.to_le_bytes());
    block
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn block_layout() {
        let segments = [Segment {
            address: 0x1000,
            data: (0..=255).collect(),
        }];
        let uf2 = from_segments(&segments, FAMILY_NRF52840);
        assert_eq!(uf2.len(), BLOCK_LEN);
        assert_eq!(word(&uf2, 0), 0x0A32_4655);
        assert_eq!(word(&uf2, 4), 0x9E5D_5157);
        assert_eq!(word(&uf2, 8), 0x2000, "familyID present flag");
        assert_eq!(word(&uf2, 12), 0x1000, "target address");
        assert_eq!(word(&uf2, 16), 256, "payload size");
        assert_eq!(word(&uf2, 20), 0, "block number");
        assert_eq!(word(&uf2, 24), 1, "block count");
        assert_eq!(word(&uf2, 28), 0xADA5_2840, "family ID");
        assert_eq!(&uf2[32..32 + 256], &segments[0].data[..]);
        assert!(
            uf2[32 + 256..508].iter().all(|&byte| byte == 0),
            "unused data area is zero"
        );
        assert_eq!(word(&uf2, 508), 0x0AB1_6F30);
    }

    #[test]
    fn unaligned_and_sparse_segments_are_padded_and_numbered_in_address_order() {
        let high = Segment {
            address: 0x2010,
            data: vec![0xAA; 4],
        };
        let straddling = Segment {
            address: 0x10FE,
            data: vec![1, 2, 3, 4],
        };
        let uf2 = from_segments(&[high, straddling], FAMILY_NRF52840);
        let blocks: Vec<&[u8]> = uf2.chunks(BLOCK_LEN).collect();
        let addresses: Vec<u32> = blocks.iter().map(|block| word(block, 12)).collect();
        assert_eq!(addresses, [0x1000, 0x1100, 0x2000]);
        for (number, block) in blocks.iter().enumerate() {
            assert_eq!(word(block, 20), number as u32);
            assert_eq!(word(block, 24), 3);
        }
        assert_eq!(&blocks[0][32 + 0xFE..32 + 0x100], &[1, 2]);
        assert_eq!(blocks[0][32], ERASED);
        assert_eq!(&blocks[1][32..34], &[3, 4]);
        assert_eq!(&blocks[2][32 + 0x10..32 + 0x14], &[0xAA; 4]);
        assert_eq!(blocks[2][32 + 0x14], ERASED);
    }
}

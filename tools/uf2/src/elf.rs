//! Reads the loadable bytes of a 32-bit little-endian ELF at their load (physical) addresses.
//!
//! It's parsed by hand, because only a few fields of the loadable segments are needed.

const MAGIC: &[u8; 4] = b"\x7FELF";
const CLASS_32: u8 = 1;
const DATA_LITTLE_ENDIAN: u8 = 1;
const PT_LOAD: u32 = 1;
const PROGRAM_HEADER_LEN: usize = 32;

const E_PHOFF: usize = 0x1C;
const E_PHENTSIZE: usize = 0x2A;
const E_PHNUM: usize = 0x2C;
const P_TYPE: usize = 0;
const P_OFFSET: usize = 4;
const P_PADDR: usize = 12;
const P_FILESZ: usize = 16;

#[derive(Debug, PartialEq, Eq)]
pub struct Segment {
    pub address: u32,
    pub data: Vec<u8>,
}

pub fn load_segments(elf: &[u8]) -> Result<Vec<Segment>, String> {
    if elf.get(..4) != Some(MAGIC) {
        return Err("not an ELF file".into());
    }
    if elf.get(4) != Some(&CLASS_32) || elf.get(5) != Some(&DATA_LITTLE_ENDIAN) {
        return Err("not a 32-bit little-endian ELF".into());
    }
    let first_header = u32_at(elf, E_PHOFF)? as usize;
    let header_len = usize::from(u16_at(elf, E_PHENTSIZE)?);
    let header_count = usize::from(u16_at(elf, E_PHNUM)?);
    if header_len < PROGRAM_HEADER_LEN {
        return Err(format!("program header entries are {header_len} bytes"));
    }
    let headers = (0..header_count).map(|index| first_header + index * header_len);
    let segments: Vec<Segment> = headers
        .filter_map(|at| segment(elf, at).transpose())
        .collect::<Result<_, _>>()?;
    if segments.is_empty() {
        return Err("no loadable segments".into());
    }
    Ok(segments)
}

/// Returns nothing for a header that loads no bytes.
fn segment(elf: &[u8], header: usize) -> Result<Option<Segment>, String> {
    let file_len = u32_at(elf, header + P_FILESZ)?;
    if u32_at(elf, header + P_TYPE)? != PT_LOAD || file_len == 0 {
        return Ok(None);
    }
    let offset = u32_at(elf, header + P_OFFSET)? as usize;
    let address = u32_at(elf, header + P_PADDR)?;
    if address.checked_add(file_len - 1).is_none() {
        return Err("segment wraps the address space".into());
    }
    let data = elf.get(offset..offset + file_len as usize);
    let data = data
        .ok_or("segment data past the end of the file")?
        .to_vec();
    Ok(Some(Segment { address, data }))
}

fn u16_at(bytes: &[u8], at: usize) -> Result<u16, String> {
    let word = bytes.get(at..at + 2).ok_or("truncated ELF header")?;
    Ok(u16::from_le_bytes([word[0], word[1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, String> {
    let word = bytes.get(at..at + 4).ok_or("truncated ELF header")?;
    Ok(u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ELF_HEADER_LEN: usize = 52;

    /// Takes (type, physical address, data) per program header.
    fn synthetic_elf(headers: &[(u32, u32, &[u8])]) -> Vec<u8> {
        let mut elf = vec![0u8; ELF_HEADER_LEN + headers.len() * PROGRAM_HEADER_LEN];
        elf[..4].copy_from_slice(MAGIC);
        elf[4] = CLASS_32;
        elf[5] = DATA_LITTLE_ENDIAN;
        elf[E_PHOFF..E_PHOFF + 4].copy_from_slice(&(ELF_HEADER_LEN as u32).to_le_bytes());
        elf[E_PHENTSIZE..E_PHENTSIZE + 2]
            .copy_from_slice(&(PROGRAM_HEADER_LEN as u16).to_le_bytes());
        elf[E_PHNUM..E_PHNUM + 2].copy_from_slice(&(headers.len() as u16).to_le_bytes());
        for (index, &(kind, physical, data)) in headers.iter().enumerate() {
            let header = ELF_HEADER_LEN + index * PROGRAM_HEADER_LEN;
            let virtual_address = physical.wrapping_add(0x1000_0000);
            let fields = [
                kind,
                elf.len() as u32,
                virtual_address,
                physical,
                data.len() as u32,
            ];
            for (field, value) in fields.iter().enumerate() {
                let at = header + 4 * field;
                elf[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
            elf.extend_from_slice(data);
        }
        elf
    }

    #[test]
    fn uses_physical_addresses_of_nonempty_load_segments() {
        let not_loaded = 4;
        let headers: [(u32, u32, &[u8]); 3] = [
            (PT_LOAD, 0x1000, &[1, 2, 3]),
            (PT_LOAD, 0x2000_0000, &[]),
            (not_loaded, 0x5000, &[9]),
        ];
        let loaded = vec![Segment {
            address: 0x1000,
            data: vec![1, 2, 3],
        }];
        assert_eq!(load_segments(&synthetic_elf(&headers)), Ok(loaded));
    }

    #[test]
    fn rejects_bad_files() {
        assert!(load_segments(b"UF2\n").is_err());
        let wraps = synthetic_elf(&[(PT_LOAD, u32::MAX, &[1, 2])]);
        assert_eq!(
            load_segments(&wraps),
            Err("segment wraps the address space".into())
        );
    }
}

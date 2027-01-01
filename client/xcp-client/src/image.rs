//! Reading the file to flash: Intel HEX, S-record, ELF or plain binary.

use object::elf::{FileHeader32, FileHeader64, PT_LOAD, SHF_ALLOC, SHT_NOBITS};
use object::read::elf::{ElfFile, FileHeader, ProgramHeader, SectionHeader};
use object::{Endianness, FileKind};
use xcp_proto::pgm::Block;

/// The bytes of the file `name` and their addresses. A binary has none of its
/// own, and goes to `address`; the other formats do without it.
pub fn parse(name: &str, data: &[u8], address: Option<u32>) -> Result<Vec<Block>, String> {
    let binary = name.to_ascii_lowercase().ends_with(".bin");
    let first = data.trim_ascii_start();
    let blocks = if data.starts_with(b"\x7FELF") && !binary {
        elf(data)?
    } else if first.starts_with(b":") && !binary {
        records(first, hex_record)?
    } else if first.starts_with(b"S") && first.get(1).is_some_and(u8::is_ascii_digit) && !binary {
        records(first, s_record)?
    } else {
        let address = address.ok_or("a binary file needs the address it goes to")?;
        vec![Block {
            address,
            data: data.to_vec(),
        }]
    };
    if blocks.iter().all(|b| b.data.is_empty()) {
        return Err("the file has no data to flash".into());
    }
    Ok(blocks)
}

/// What one line of a HEX or S-record file says.
enum Record {
    Data(u32, Vec<u8>),
    /// Nothing to flash, as a start address.
    Other,
    End,
}

/// Reads a file of records. `base` of the HEX format is kept between lines.
fn records(
    text: &[u8],
    read: fn(&str, &mut u32) -> Result<Record, String>,
) -> Result<Vec<Block>, String> {
    let text = std::str::from_utf8(text).map_err(|_| "not a text file")?;
    let mut out: Vec<Block> = Vec::new();
    let mut base = 0;
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match read(line, &mut base).map_err(|e| format!("line {}: {e}", i + 1))? {
            Record::Data(address, data) => match out.last_mut() {
                Some(b) if u64::from(b.address) + b.data.len() as u64 == u64::from(address) => {
                    b.data.extend(data);
                }
                _ => out.push(Block { address, data }),
            },
            Record::Other => {}
            Record::End => return Ok(out),
        }
    }
    Err("the file has no end record: it is cut off".into())
}

fn bytes(hex: &str) -> Result<Vec<u8>, String> {
    if !hex.len().is_multiple_of(2) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("not a hexadecimal record".into());
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|e| e.to_string()))
        .collect()
}

fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |s, b| s.wrapping_add(*b))
}

fn hex_record(line: &str, base: &mut u32) -> Result<Record, String> {
    let r = bytes(line.strip_prefix(':').ok_or("no colon")?)?;
    if r.len() < 5 || r.len() != usize::from(r[0]) + 5 {
        return Err("wrong length".into());
    }
    if sum(&r) != 0 {
        return Err("wrong checksum".into());
    }
    let offset = u32::from(u16::from_be_bytes([r[1], r[2]]));
    let data = &r[4..r.len() - 1];
    match (r[3], data) {
        (0, _) => {
            let address = base.checked_add(offset).ok_or("address beyond 32 bits")?;
            Ok(Record::Data(address, data.to_vec()))
        }
        (1, _) => Ok(Record::End),
        (2, &[a, b]) => {
            *base = u32::from(u16::from_be_bytes([a, b])) << 4;
            Ok(Record::Other)
        }
        (4, &[a, b]) => {
            *base = u32::from(u16::from_be_bytes([a, b])) << 16;
            Ok(Record::Other)
        }
        (3 | 5, _) => Ok(Record::Other),
        (kind, _) => Err(format!("bad record of type {kind:02X}")),
    }
}

fn s_record(line: &str, _: &mut u32) -> Result<Record, String> {
    let digits = line.strip_prefix('S').ok_or("no S")?;
    let kind = digits.chars().next().unwrap_or(' ');
    let r = bytes(digits.get(1..).unwrap_or(""))?;
    if r.len() < 3 || r.len() != usize::from(r[0]) + 1 {
        return Err("wrong length".into());
    }
    if sum(&r) != 0xFF {
        return Err("wrong checksum".into());
    }
    let width = match kind {
        '1' => 2,
        '2' => 3,
        '3' => 4,
        '7'..='9' => return Ok(Record::End),
        '0' | '5' | '6' => return Ok(Record::Other),
        _ => return Err(format!("bad record S{kind}")),
    };
    let body = &r[1..r.len() - 1];
    if body.len() < width {
        return Err("wrong length".into());
    }
    let (address, data) = body.split_at(width);
    let address = address.iter().fold(0, |a, b| a << 8 | u32::from(*b));
    Ok(Record::Data(address, data.to_vec()))
}

fn elf(data: &[u8]) -> Result<Vec<Block>, String> {
    match FileKind::parse(data) {
        Ok(FileKind::Elf32) => sections::<FileHeader32<Endianness>>(data),
        Ok(FileKind::Elf64) => sections::<FileHeader64<Endianness>>(data),
        Ok(_) => Err("not an ELF file".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// The sections that are loaded, at their load addresses: initialised
/// variables lie in the flash, and not where they are used.
fn sections<H: FileHeader<Endian = Endianness>>(data: &[u8]) -> Result<Vec<Block>, String> {
    let file = ElfFile::<H>::parse(data).map_err(|e| e.to_string())?;
    let e = file.endian();
    let mut out = Vec::new();
    for s in file.elf_section_table().iter() {
        let flags = s.sh_flags(e);
        let size: u64 = s.sh_size(e).into();
        if !flags.contains(SHF_ALLOC) || s.sh_type(e) == SHT_NOBITS || size == 0 {
            continue;
        }
        let offset: u64 = s.sh_offset(e).into();
        let load = file.elf_program_headers().iter().find_map(|p| {
            let (from, len): (u64, u64) = (p.p_offset(e).into(), p.p_filesz(e).into());
            let inside = offset >= from && offset + size <= from.checked_add(len)?;
            let load: u64 = p.p_paddr(e).into();
            (p.p_type(e) == PT_LOAD && inside).then(|| load.checked_add(offset - from))?
        });
        let Some(load) = load else { continue };
        let address = u32::try_from(load)
            .map_err(|_| format!("the load address 0x{load:X} is beyond 32 bits"))?;
        let data = s.data(e, data).map_err(|e| e.to_string())?.to_vec();
        out.push(Block { address, data });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(address: u32, data: &[u8]) -> Block {
        Block {
            address,
            data: data.to_vec(),
        }
    }

    #[test]
    fn intel_hex() {
        let text = b":020000040800F2\r\n:0400000001020304F2\r\n:02000400AABB95\r\n:01100000 5A\r\n";
        assert!(parse("a.hex", text, None).is_err());
        let text =
            b":020000040800F2\n:0400000001020304F2\n:02000400AABB95\n:011000005A95\n:00000001FF\n";
        assert_eq!(
            parse("a.hex", text, None).unwrap(),
            [
                block(0x0800_0000, &[1, 2, 3, 4, 0xAA, 0xBB]),
                block(0x0800_1000, &[0x5A])
            ]
        );
    }

    #[test]
    fn damaged_hex_is_an_error() {
        let checksum = b":0400000001020305F2\n:00000001FF\n";
        assert!(
            parse("a.hex", checksum, None)
                .unwrap_err()
                .contains("line 1")
        );
        let cut = b":0400000001020304F2\n";
        assert!(parse("a.hex", cut, None).unwrap_err().contains("cut off"));
        assert!(parse("a.hex", b":00000001FF\n", None).is_err());
    }

    #[test]
    fn s_records() {
        let text = b"S0030000FC\nS1051000AABB85\nS30608001000 5A87\nS9030000FC\n";
        assert!(parse("a.srec", text, None).is_err());
        let text = b"S0030000FC\nS1051000AABB85\nS306080010005A87\nS9030000FC\n";
        assert_eq!(
            parse("a.srec", text, None).unwrap(),
            [block(0x1000, &[0xAA, 0xBB]), block(0x0800_1000, &[0x5A])]
        );
    }

    #[test]
    fn a_binary_needs_an_address_and_is_not_guessed_at() {
        assert!(parse("a.bin", b":00000001FF", None).is_err());
        let b = parse("a.bin", b":00000001FF", Some(0x100)).unwrap();
        assert_eq!(b, [block(0x100, b":00000001FF")]);
    }

    /// An ELF file with .data used at 0x20000000 and stored at 0x08000100,
    /// and .bss, which is not stored.
    #[test]
    fn elf_sections_go_to_their_load_addresses() {
        let half = |v: u16| v.to_le_bytes().to_vec();
        let word = |v: u32| v.to_le_bytes().to_vec();
        let words = |v: &[u32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let mut f = b"\x7FELF\x01\x01\x01\0\0\0\0\0\0\0\0\0".to_vec();
        f.extend([half(2), half(40), word(1), word(0)].concat());
        f.extend([word(52), word(88), word(0)].concat()); // program, section headers
        f.extend([half(52), half(32), half(1), half(40), half(4), half(3)].concat());
        f.extend(words(&[1, 84, 0x2000_0000, 0x0800_0100, 4, 8, 6, 4]));
        f.extend([1, 2, 3, 4]); // at 84
        f.extend([0; 40]);
        f.extend(words(&[0, 1, 3, 0x2000_0000, 84, 4, 0, 0, 4, 0]));
        f.extend(words(&[0, 8, 3, 0x2000_0004, 88, 4, 0, 0, 4, 0]));
        f.extend(words(&[0, 3, 0, 0, 88, 1, 0, 0, 1, 0])); // names
        let blocks = parse("firmware", &f, None).unwrap();
        assert_eq!(blocks, [block(0x0800_0100, &[1, 2, 3, 4])]);
    }
}

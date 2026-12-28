//! Purpose: Read the XCP transport record `dk_xcp_transport_cfg` from an ELF, so the A2L carries
//! the CAN identifiers, rates and packet sizes the image was built with (XCP_ON_CAN, XCP_ON_SCI,
//! PROTOCOL_LAYER).
//! Rationale: A master on a multi-ECU bus needs each ECU's own identifiers; reading them from the
//! linked image keeps the A2L in step with the firmware, as addresses already are.
//! Assumptions: The record is the 40-byte layout version 1 of `dk_xcp_transport.h` in the
//! simulink_DEVKIT-MPC5744P firmware, in the ELF's byte order, in a section with file contents.
//! A linked Windows program has no symbols: there the record is the section `xcp_tl`.
//! Constraints: No record means no transport blocks and no error; a malformed record is an error
//! naming the entry and field.
//! Reference: Req: XCP-014-1, XCP-014-2, XCP-014-3 (simulink_DEVKIT-MPC5744P reqs/sss/SSS-003)

use object::{Object, ObjectSection, ObjectSymbol};

pub const SYMBOL: &str = "dk_xcp_transport_cfg";
/// Section that holds nothing but the record, for images without symbols.
pub const SECTION: &str = "xcp_tl";
const MAGIC: u32 = 0x5843_5054; // "XCPT"
const VERSION: u16 = 1;
const ENTRY: usize = 40;

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Can {
        cro_id: u32,
        dto_id: u32,
        extended: bool,
    },
    /// `format` packs parity (0 none, 1 even, 2 odd) in bits 0..1 and two stop bits in bit 2.
    Uart { format: u8 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Transport {
    pub link: Link,
    pub instance: u8,
    /// CAN bit rate or UART baud rate, bit/s.
    pub rate: u32,
    pub max_cto: u16,
    pub max_dto: u16,
    /// T1..T7 in ms.
    pub timeouts: [u16; 7],
}

/// Every entry of the record, or none when the image has no record.
pub fn read_transports(file: &object::File) -> Result<Vec<Transport>, String> {
    let Some(sym) = file
        .symbols()
        .find(|s| !s.is_undefined() && s.name() == Ok(SYMBOL))
    else {
        return match file.section_by_name(SECTION) {
            Some(section) => section_record(file, &section),
            None => Ok(Vec::new()),
        };
    };
    let size = match sym.size() as usize {
        0 if file.format() != object::BinaryFormat::Elf => unsized_record(file, &sym),
        size => size,
    };
    if size == 0 || size % ENTRY != 0 {
        return Err(format!(
            "{SYMBOL}: {size} bytes is not a whole number of {ENTRY}-byte entries"
        ));
    }
    let bytes = symbol_bytes(file, &sym, size)
        .ok_or_else(|| format!("{SYMBOL}: no section holds its contents"))?;
    decode_all(bytes, file.is_little_endian())
}

fn decode_all(bytes: &[u8], little: bool) -> Result<Vec<Transport>, String> {
    bytes
        .chunks(ENTRY)
        .enumerate()
        .map(|(i, e)| decode(i, e, little))
        .collect()
}

/// The record in its own section. The linker fills the section up with zeroes.
fn section_record(
    file: &object::File,
    section: &object::Section,
) -> Result<Vec<Transport>, String> {
    let data = section.data().map_err(|e| format!("{SECTION}: {e}"))?;
    let used = data.len() - data.iter().rev().take_while(|b| **b == 0).count();
    let size = used.next_multiple_of(ENTRY);
    let bytes = data
        .get(..size)
        .ok_or_else(|| format!("{SECTION}: {} bytes hold no whole entry", data.len()))?;
    decode_all(bytes, file.is_little_endian())
}

/// The size of the record in a PE or COFF file, whose symbols have none: the first entry and those
/// after it that begin with the magic number.
fn unsized_record(file: &object::File, sym: &object::Symbol) -> usize {
    let mut size = ENTRY;
    while let Some(bytes) = symbol_bytes(file, sym, size + ENTRY)
        && bytes[size..size + 4] == bytes[..4]
    {
        size += ENTRY;
    }
    size
}

/// The symbol's bytes, from its own section: in an object file every section starts at 0, so the
/// address alone does not say which section holds it.
fn symbol_bytes<'a>(file: &'a object::File, sym: &object::Symbol, size: usize) -> Option<&'a [u8]> {
    let section = file.section_by_index(sym.section_index()?).ok()?;
    let data = section.data().ok()?;
    let off = sym.address().checked_sub(section.address())? as usize;
    data.get(off..off.checked_add(size)?)
}

fn decode(index: usize, e: &[u8], little: bool) -> Result<Transport, String> {
    let u16_at = |o: usize| {
        let b = [e[o], e[o + 1]];
        if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        }
    };
    let u32_at = |o: usize| {
        let b = [e[o], e[o + 1], e[o + 2], e[o + 3]];
        if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };
    let bad = |field: &str, why: String| Err(format!("{SYMBOL}[{index}].{field}: {why}"));
    let magic = u32_at(0);
    if magic != MAGIC {
        return bad("magic", format!("0x{magic:08X}, expected 0x{MAGIC:08X}"));
    }
    let version = u16_at(4);
    if version != VERSION {
        return bad(
            "version",
            format!("{version}, this xcp-a2l reads {VERSION}"),
        );
    }
    let mut timeouts = [0u16; 7];
    for (k, t) in timeouts.iter_mut().enumerate() {
        *t = u16_at(26 + 2 * k);
    }
    let link = match e[6] {
        1 => {
            let (cro_id, dto_id, extended) = (u32_at(12), u32_at(16), e[20] != 0);
            let max = if extended { 0x1FFF_FFFF } else { 0x7FF };
            if cro_id > max {
                return bad("cro_id", format!("0x{cro_id:X} exceeds 0x{max:X}"));
            }
            if dto_id > max {
                return bad("dto_id", format!("0x{dto_id:X} exceeds 0x{max:X}"));
            }
            if cro_id == dto_id {
                return bad("dto_id", format!("equals cro_id 0x{cro_id:X}"));
            }
            Link::Can {
                cro_id,
                dto_id,
                extended,
            }
        }
        2 => Link::Uart { format: e[21] },
        k => return bad("kind", format!("{k} is neither 1 (CAN) nor 2 (UART)")),
    };
    Ok(Transport {
        link,
        instance: e[7],
        rate: u32_at(8),
        max_cto: u16_at(22),
        max_dto: u16_at(24),
        timeouts,
    })
}

/// Purpose: The largest DAQ entry in bytes that fits a packet of every transport.
/// Rationale: The servers refuse a larger one (`MAX_ENTRY_SIZE` of `xcp_core.c`): a packet also has
/// the PID and, in a list with timestamps, 4 bytes of time. On CAN that leaves 3.
pub fn max_odt_entry(transports: &[Transport]) -> u16 {
    let dto = transports.iter().map(|x| x.max_dto).min();
    dto.map_or(0xF8, |dto| dto.saturating_sub(5).clamp(1, 0xF8))
}

/// Purpose: IF_DATA XCP text for the transports: one PROTOCOL_LAYER, then one XCP_ON_CAN or
/// XCP_ON_SCI per entry, indented for the module level.
/// Rationale: ASAM orders PROTOCOL_LAYER first and the transport layers last in IF_DATA XCP, so
/// the caller writes `head` before DAQ and `tail` after it.
/// Constraints: PROTOCOL_LAYER takes the largest MAX_CTO / MAX_DTO and the first entry's timeouts;
/// a 29-bit identifier has bit 31 set (ASAM XCP on CAN).
/// Reference: Req: XCP-014-2 (simulink_DEVKIT-MPC5744P reqs/sss/SSS-003)
pub fn if_data(transports: &[Transport], little_endian: bool) -> (String, String) {
    let Some(first) = transports.first() else {
        return (String::new(), String::new());
    };
    let t = first.timeouts;
    let cto = transports.iter().map(|x| x.max_cto).max().unwrap_or(8);
    let dto = transports.iter().map(|x| x.max_dto).max().unwrap_or(8);
    let order = if little_endian {
        "BYTE_ORDER_MSB_LAST"
    } else {
        "BYTE_ORDER_MSB_FIRST"
    };
    let head = format!(
        "      /begin PROTOCOL_LAYER 0x0100 {} {} {} {} {} {} {} {cto} {dto} {order} ADDRESS_GRANULARITY_BYTE /end PROTOCOL_LAYER\n",
        t[0], t[1], t[2], t[3], t[4], t[5], t[6]
    );
    let mut tail = String::new();
    for x in transports {
        match &x.link {
            Link::Can {
                cro_id,
                dto_id,
                extended,
            } => {
                let flag = if *extended { 0x8000_0000 } else { 0 };
                tail.push_str(&format!(
                    "      /begin XCP_ON_CAN 0x0100 /* FlexCAN_{} */ CAN_ID_MASTER 0x{:X} CAN_ID_SLAVE 0x{:X} BAUDRATE {} /end XCP_ON_CAN\n",
                    x.instance,
                    cro_id | flag,
                    dto_id | flag,
                    x.rate
                ));
            }
            Link::Uart { format } => {
                let parity = ["none", "even", "odd", "?"][(*format & 3) as usize];
                let stop = if *format & 4 != 0 { 2 } else { 1 };
                tail.push_str(&format!(
                    "      /begin XCP_ON_SCI 0x0100 {} 0x50 SINGLE HEADER_LEN_CTR_WORD NO_CHECKSUM /* LINFlexD_{} 8 data bits, parity {parity}, {stop} stop bit(s) */ /end XCP_ON_SCI\n",
                    x.rate, x.instance
                ));
            }
        }
    }
    (head, tail)
}

//! Purpose: Read `dk_xcp_limits` from an ELF so CHARACTERISTIC min/max match the
//! firmware write check, not only the datatype range.
//! Rationale: `dkXcpLimitsEmit` already clamps each Simulink.Parameter Min/Max to the
//! type range and stores the result in the image. The A2L should publish those same bounds.
//! Assumptions: Layout is the 16-byte `dk_xcp_limit_t` of the MPC5744P firmware: 32-bit
//! address, u16 count, u8 type, one pad byte, then two IEEE-754 floats, in the ELF byte order.
//! Constraints: A missing table is not an error. A table whose size is not a multiple of 16
//! is an error. Entries are matched to CHARACTERISTIC records by address.
//! Reference: Req: SRS011, IRS012, plans/20261225_014957_library-tofix-closeout.md

use object::{Object, ObjectSection, ObjectSymbol};

pub const TABLE: &str = "dk_xcp_limits";
pub const COUNT: &str = "dk_xcp_limit_count";
const ENTRY: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub struct Limit {
    pub address: u64,
    pub min: f64,
    pub max: f64,
}

/// Every entry of the table, or none when the image has no table.
pub fn read_limits(file: &object::File) -> Result<Vec<Limit>, String> {
    let Some(sym) = file
        .symbols()
        .find(|s| !s.is_undefined() && s.name() == Ok(TABLE))
    else {
        return Ok(Vec::new());
    };
    let size = sym.size() as usize;
    if size == 0 || size % ENTRY != 0 {
        return Err(format!(
            "{TABLE}: {size} bytes is not a whole number of {ENTRY}-byte entries"
        ));
    }
    let bytes = symbol_bytes(file, &sym, size)
        .ok_or_else(|| format!("{TABLE}: no section holds its contents"))?;
    let little = file.is_little_endian();
    let mut out = Vec::new();
    for e in bytes.chunks(ENTRY) {
        out.push(decode(e, little));
    }
    if let Some(count_sym) = file
        .symbols()
        .find(|s| !s.is_undefined() && s.name() == Ok(COUNT))
    {
        if let Some(raw) = symbol_bytes(file, &count_sym, 2) {
            let n = if little {
                u16::from_le_bytes([raw[0], raw[1]])
            } else {
                u16::from_be_bytes([raw[0], raw[1]])
            } as usize;
            if n != out.len() {
                return Err(format!(
                    "{COUNT} is {n} and {TABLE} has {} entries",
                    out.len()
                ));
            }
        }
    }
    Ok(out)
}

fn symbol_bytes<'a>(file: &'a object::File, sym: &object::Symbol, size: usize) -> Option<&'a [u8]> {
    let section = file.section_by_index(sym.section_index()?).ok()?;
    let data = section.data().ok()?;
    let off = sym.address().checked_sub(section.address())? as usize;
    data.get(off..off.checked_add(size)?)
}

fn decode(e: &[u8], little: bool) -> Limit {
    let u32_at = |o: usize| {
        let b = [e[o], e[o + 1], e[o + 2], e[o + 3]];
        if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };
    Limit {
        address: u32_at(0) as u64,
        min: f32::from_bits(u32_at(8)) as f64,
        max: f32::from_bits(u32_at(12)) as f64,
    }
}

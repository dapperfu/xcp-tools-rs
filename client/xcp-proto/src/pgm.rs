//! Flash programming (PGM): the commands, and [`flash`], which erases,
//! programs, checks and restarts a server with them.
//!
//! A server that can be flashed sets the PGM bit in its CONNECT response,
//! see [`ConnectInfo::supports_pgm`]. Its flash is addressed in absolute mode
//! and written with one PROGRAM command at a time.

use crate::master::{ConnectInfo, Result, XcpError, XcpMaster, cmd};
use std::fmt;
use std::time::Duration;
use xcp_wire::{ErrorCode, resource};

/// Longest wait for the erasure of one range. EV_CMD_PENDING extends it.
const CLEAR_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest wait for the other programming commands.
const PROGRAM_TIMEOUT: Duration = Duration::from_secs(5);
/// Bytes read back at once, between two calls of the progress function.
const VERIFY_CHUNK: usize = 1024;

/// PGM_PROPERTIES bits (GET_PGM_PROCESSOR_INFO).
mod property {
    pub const ABSOLUTE: u8 = 0x01;
    pub const FUNCTIONAL: u8 = 0x02;
    pub const COMPRESSION_REQUIRED: u8 = 0x08;
    pub const ENCRYPTION_REQUIRED: u8 = 0x20;
}

impl ConnectInfo {
    /// The server can be flashed.
    pub fn supports_pgm(&self) -> bool {
        self.resource & resource::PGM != 0
    }
}

/// One flash sector (GET_SECTOR_INFO).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sector {
    pub number: u8,
    pub address: u32,
    pub length: u32,
    /// Place in the order the sectors are erased in.
    pub clear_order: u8,
    /// Place in the order the sectors are programmed in.
    pub program_order: u8,
}

/// What a server says about its flash. Both commands behind it are optional,
/// so all of it can be missing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PgmInfo {
    /// PGM_PROPERTIES.
    pub properties: Option<u8>,
    pub sectors: Vec<Sector>,
}

/// Bytes and the address they belong at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub address: u32,
    pub data: Vec<u8>,
}

impl Block {
    fn end(&self) -> u64 {
        u64::from(self.address) + self.data.len() as u64
    }
}

/// What [`flash`] does to a server for an image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// Ranges to erase, address and length, in this order.
    pub clear: Vec<(u32, u32)>,
    /// What to program, in this order.
    pub program: Vec<Block>,
}

impl Plan {
    /// Erases the sectors the image lies in, or exactly the image when the
    /// server does not name its sectors. Fails when the image does not fit.
    pub fn new(info: &PgmInfo, image: &[Block]) -> std::result::Result<Plan, String> {
        if let Some(p) = info.properties {
            if p & (property::ABSOLUTE | property::FUNCTIONAL) == property::FUNCTIONAL {
                return Err("the server only has the functional access mode".into());
            }
            if p & property::COMPRESSION_REQUIRED != 0 {
                return Err("the server only takes compressed data".into());
            }
            if p & property::ENCRYPTION_REQUIRED != 0 {
                return Err("the server only takes encrypted data".into());
            }
        }
        let image = merge(image)?;
        if info.sectors.is_empty() {
            return Ok(Plan {
                clear: image
                    .iter()
                    .map(|b| (b.address, b.data.len() as u32))
                    .collect(),
                program: image,
            });
        }
        let mut parts: Vec<(&Sector, Block)> = Vec::new();
        for s in &info.sectors {
            let (start, end) = (
                u64::from(s.address),
                u64::from(s.address) + u64::from(s.length),
            );
            for b in &image {
                let from = start.max(u64::from(b.address));
                let to = end.min(b.end());
                if from < to {
                    let at = |a: u64| (a - u64::from(b.address)) as usize;
                    let data = b.data[at(from)..at(to)].to_vec();
                    let address = from as u32;
                    parts.push((s, Block { address, data }));
                }
            }
        }
        let inside: usize = parts.iter().map(|(_, b)| b.data.len()).sum();
        let wanted: usize = image.iter().map(|b| b.data.len()).sum();
        if inside < wanted {
            return Err(format!(
                "{} of {wanted} bytes of the image are outside the flash of the server",
                wanted - inside
            ));
        }
        if inside > wanted {
            return Err("the server names flash sectors that overlap".into());
        }
        let mut used: Vec<&Sector> = parts.iter().map(|(s, _)| *s).collect();
        used.dedup();
        used.sort_by_key(|s| (s.clear_order, s.number));
        parts.sort_by_key(|(s, b)| (s.program_order, s.number, b.address));
        Ok(Plan {
            clear: used.iter().map(|s| (s.address, s.length)).collect(),
            program: parts.into_iter().map(|(_, b)| b).collect(),
        })
    }

    /// Bytes that are erased.
    pub fn clear_size(&self) -> u64 {
        self.clear.iter().map(|(_, n)| u64::from(*n)).sum()
    }

    /// Bytes that are programmed.
    pub fn program_size(&self) -> u64 {
        self.program.iter().map(|b| b.data.len() as u64).sum()
    }
}

/// The blocks by address, those that touch joined.
fn merge(image: &[Block]) -> std::result::Result<Vec<Block>, String> {
    let mut sorted: Vec<&Block> = image.iter().filter(|b| !b.data.is_empty()).collect();
    sorted.sort_by_key(|b| b.address);
    let mut out: Vec<Block> = Vec::new();
    for b in sorted {
        if b.end() > 1 << 32 {
            return Err("the image goes beyond the 32-bit addresses".into());
        }
        match out.last_mut() {
            Some(last) if last.end() > u64::from(b.address) => {
                return Err(format!("the image has two values for 0x{:08X}", b.address));
            }
            Some(last) if last.end() == u64::from(b.address) => {
                last.data.extend_from_slice(&b.data);
            }
            _ => out.push(b.clone()),
        }
    }
    if out.is_empty() {
        return Err("the image is empty".into());
    }
    Ok(out)
}

/// What [`flash`] is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Erase,
    Program,
    Verify,
}

/// How far a step is, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub step: Step,
    pub done: u64,
    pub total: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Read the flash back and compare it with the image.
    pub verify: bool,
    /// Restart the server afterwards, which ends the connection.
    pub reset: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            verify: true,
            reset: true,
        }
    }
}

/// How a successful [`flash`] ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// The flash was read back and equals the image.
    pub verified: bool,
    /// The server refused to be read, although [`Options::verify`] was set:
    /// its answer.
    pub unreadable: Option<String>,
}

/// Why [`flash`] ended early.
#[derive(Debug)]
pub enum Fault {
    /// The server cannot take this image. Nothing was changed.
    Refused(String),
    Xcp(XcpError),
    /// The flash differs from the image from this address on.
    Mismatch {
        address: u32,
    },
    Cancelled,
}

#[derive(Debug)]
pub struct FlashError {
    pub fault: Fault,
    /// The erasure had begun, so the server may have no working program now.
    pub erased: bool,
}

impl fmt::Display for FlashError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.fault {
            Fault::Refused(why) => write!(f, "{why}")?,
            Fault::Xcp(e) => write!(f, "{e}")?,
            Fault::Mismatch { address } => {
                write!(f, "the flash differs from the image at 0x{address:08X}")?;
            }
            Fault::Cancelled => write!(f, "cancelled")?,
        }
        if self.erased {
            write!(f, "; the flash is incomplete, so flash again")?;
        }
        Ok(())
    }
}
impl std::error::Error for FlashError {}

impl XcpMaster {
    /// PROGRAM_START. Returns MAX_CTO_PGM, the longest programming command.
    pub fn program_start(&mut self) -> Result<u8> {
        let r = self.program_command(cmd::PROGRAM_START, &[])?;
        Ok(match r.get(3) {
            Some(&n) if n >= 8 => n,
            _ => self.info.max_cto,
        })
    }

    /// PROGRAM_CLEAR in absolute mode: erases `length` bytes from the MTA.
    pub fn program_clear(&mut self, length: u32) -> Result<()> {
        let mut data = [0u8; 7];
        data[3..].copy_from_slice(&self.put_u32(length));
        self.program_command(cmd::PROGRAM_CLEAR, &data).map(|_| ())
    }

    /// PROGRAM: writes `data` at the MTA, which moves on. No data ends the
    /// programming sequence.
    pub fn program(&mut self, data: &[u8]) -> Result<()> {
        let n = u8::try_from(data.len())
            .map_err(|_| XcpError::Unsupported("PROGRAM with more than 255 bytes".into()))?;
        let mut counted = vec![n];
        counted.extend_from_slice(data);
        self.program_command(cmd::PROGRAM, &counted).map(|_| ())
    }

    /// PROGRAM_RESET: the server restarts and is disconnected. It may do so
    /// without an answer.
    pub fn program_reset(&mut self) -> Result<()> {
        match self.program_command(cmd::PROGRAM_RESET, &[]) {
            Err(e @ XcpError::Slave { .. }) => Err(e),
            // An answer, silence, or a connection the restart has closed.
            _ => {
                self.set_disconnected();
                Ok(())
            }
        }
    }

    /// GET_PGM_PROCESSOR_INFO: (properties, number of sectors).
    pub fn get_pgm_processor_info(&mut self) -> Result<(u8, u8)> {
        let r = self.program_command(cmd::GET_PGM_PROCESSOR_INFO, &[])?;
        Self::expect_len(cmd::GET_PGM_PROCESSOR_INFO, &r, 3)?;
        Ok((r[1], r[2]))
    }

    /// GET_SECTOR_INFO, for the address and the length of a sector.
    pub fn get_sector_info(&mut self, number: u8) -> Result<Sector> {
        let start = self.program_command(cmd::GET_SECTOR_INFO, &[0, number])?;
        Self::expect_len(cmd::GET_SECTOR_INFO, &start, 8)?;
        let length = self.program_command(cmd::GET_SECTOR_INFO, &[1, number])?;
        Self::expect_len(cmd::GET_SECTOR_INFO, &length, 8)?;
        Ok(Sector {
            number,
            address: self.get_u32(&start[4..8]),
            length: self.get_u32(&length[4..8]),
            clear_order: start[1],
            program_order: start[2],
        })
    }

    /// What the server says about its flash. What it rejects is left out.
    pub fn get_pgm_info(&mut self) -> Result<PgmInfo> {
        let (properties, count) = match self.get_pgm_processor_info() {
            Ok(info) => info,
            Err(XcpError::Slave { .. }) => return Ok(PgmInfo::default()),
            Err(e) => return Err(e),
        };
        let mut sectors = Vec::new();
        for number in 0..count {
            match self.get_sector_info(number) {
                Ok(s) => sectors.push(s),
                // Some of the sectors would look like all of them.
                Err(XcpError::Slave { .. }) => {
                    sectors.clear();
                    break;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(PgmInfo {
            properties: Some(properties),
            sectors,
        })
    }

    /// Runs `f` with another command timeout, again while the server is busy.
    fn patient<T>(
        &mut self,
        timeout: Duration,
        mut f: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let normal = std::mem::replace(&mut self.timeout, timeout);
        let end = self.now() + timeout;
        let result = loop {
            match f(self) {
                Err(XcpError::Slave { code, .. })
                    if code == ErrorCode::CmdBusy.code() && self.now() < end =>
                {
                    if let Err(e) = self.poll(Duration::from_millis(10)) {
                        break Err(e);
                    }
                }
                r => break r,
            }
        };
        self.timeout = normal;
        result
    }
}

/// Flashes `image` into the connected server: erases the flash it needs,
/// programs it, reads it back and restarts the server, the last two as
/// `options` say. DAQ must be stopped.
///
/// `progress` is called before each command; `false` from it cancels. All
/// checks are made before the erasure. After an error behind that point the
/// server is not restarted, so that it can be flashed again.
pub fn flash(
    m: &mut XcpMaster,
    image: &[Block],
    options: Options,
    progress: &mut dyn FnMut(Progress) -> bool,
) -> std::result::Result<Outcome, FlashError> {
    let refused = |why: &str| {
        Err(FlashError {
            fault: Fault::Refused(why.into()),
            erased: false,
        })
    };
    let before = |e: XcpError| FlashError {
        fault: Fault::Xcp(e),
        erased: false,
    };
    if !m.info.supports_pgm() {
        return refused("the server does not offer flash programming (PGM)");
    }
    if m.info.address_granularity != 1 {
        return refused("only servers with byte addresses can be flashed");
    }
    let (_, protection, _) = m.get_status().map_err(before)?;
    if protection & resource::PGM != 0 {
        return refused("flash programming is locked with seed and key, which is not supported");
    }
    let info = m.get_pgm_info().map_err(before)?;
    let plan = match Plan::new(&info, image) {
        Ok(plan) => plan,
        Err(why) => return refused(&why),
    };
    let max_cto = m
        .patient(PROGRAM_TIMEOUT, |m| m.program_start())
        .map_err(before)?;

    // UPLOAD has to fit the limits of both modes.
    let normal = m.info.max_cto;
    m.info.max_cto = normal.min(max_cto);
    let mut erased = false;
    let result = run(m, &plan, options, max_cto, &mut erased, progress);
    m.info.max_cto = normal;
    result.map_err(|fault| FlashError { fault, erased })
}

fn run(
    m: &mut XcpMaster,
    plan: &Plan,
    options: Options,
    max_cto: u8,
    erased: &mut bool,
    progress: &mut dyn FnMut(Progress) -> bool,
) -> std::result::Result<Outcome, Fault> {
    let mut report = |step, done, total| {
        if progress(Progress { step, done, total }) {
            Ok(())
        } else {
            Err(Fault::Cancelled)
        }
    };

    let (mut done, total) = (0, plan.clear_size());
    for &(address, length) in &plan.clear {
        report(Step::Erase, done, total)?;
        m.set_mta(address, 0).map_err(Fault::Xcp)?;
        *erased = true;
        m.patient(CLEAR_TIMEOUT, |m| m.program_clear(length))
            .map_err(Fault::Xcp)?;
        done += u64::from(length);
    }

    let (mut done, total) = (0, plan.program_size());
    let mut mta = None;
    for block in &plan.program {
        if mta != Some(u64::from(block.address)) {
            m.set_mta(block.address, 0).map_err(Fault::Xcp)?;
        }
        for data in block.data.chunks(usize::from(max_cto) - 2) {
            report(Step::Program, done, total)?;
            m.patient(PROGRAM_TIMEOUT, |m| m.program(data))
                .map_err(Fault::Xcp)?;
            done += data.len() as u64;
        }
        mta = Some(block.end());
    }
    // Once, at the very end: a boot loader closes its session here.
    m.patient(PROGRAM_TIMEOUT, |m| m.program(&[]))
        .map_err(Fault::Xcp)?;

    let mut outcome = Outcome {
        verified: false,
        unreadable: None,
    };
    if options.verify {
        match verify(m, plan, &mut report) {
            Ok(()) => outcome.verified = true,
            Err(Fault::Xcp(e @ XcpError::Slave { .. })) => {
                outcome.unreadable = Some(e.to_string());
            }
            Err(e) => return Err(e),
        }
    }
    if options.reset {
        m.program_reset().map_err(Fault::Xcp)?;
    }
    report_end(&mut report, options, total);
    Ok(outcome)
}

/// Shows the last step as complete. It is too late to cancel.
fn report_end(
    report: &mut dyn FnMut(Step, u64, u64) -> std::result::Result<(), Fault>,
    options: Options,
    total: u64,
) {
    let step = if options.verify {
        Step::Verify
    } else {
        Step::Program
    };
    let _ = report(step, total, total);
}

fn verify(
    m: &mut XcpMaster,
    plan: &Plan,
    report: &mut dyn FnMut(Step, u64, u64) -> std::result::Result<(), Fault>,
) -> std::result::Result<(), Fault> {
    let (mut done, total) = (0, plan.program_size());
    for block in &plan.program {
        let mut address = block.address;
        for want in block.data.chunks(VERIFY_CHUNK) {
            report(Step::Verify, done, total)?;
            let have = m.read_memory(address, 0, want.len()).map_err(Fault::Xcp)?;
            if let Some(i) = want.iter().zip(&have).position(|(a, b)| a != b) {
                return Err(Fault::Mismatch {
                    address: address + i as u32,
                });
            }
            done += want.len() as u64;
            address = address.wrapping_add(want.len() as u32);
        }
    }
    Ok(())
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
    fn sector(number: u8, address: u32, clear_order: u8, program_order: u8) -> Sector {
        Sector {
            number,
            address,
            length: 0x10,
            clear_order,
            program_order,
        }
    }

    #[test]
    fn without_sectors_exactly_the_image_is_erased() {
        let image = [block(0x20, &[3]), block(0x10, &[1]), block(0x11, &[2])];
        let plan = Plan::new(&PgmInfo::default(), &image).unwrap();
        assert_eq!(plan.clear, [(0x10, 2), (0x20, 1)]);
        assert_eq!(plan.program, [block(0x10, &[1, 2]), block(0x20, &[3])]);
    }

    #[test]
    fn sectors_are_erased_whole_and_in_the_order_of_the_server() {
        let info = PgmInfo {
            properties: Some(1),
            sectors: vec![
                sector(0, 0x100, 1, 0),
                sector(1, 0x110, 0, 1),
                sector(2, 0x120, 2, 2),
            ],
        };
        let plan = Plan::new(&info, &[block(0x10E, &[1, 2, 3, 4])]).unwrap();
        assert_eq!(plan.clear, [(0x110, 0x10), (0x100, 0x10)]);
        assert_eq!(plan.program, [block(0x10E, &[1, 2]), block(0x110, &[3, 4])]);
        assert_eq!((plan.clear_size(), plan.program_size()), (0x20, 4));
        assert!(Plan::new(&info, &[block(0x12F, &[1, 2])]).is_err());
    }

    #[test]
    fn bad_images_and_modes_are_refused() {
        let any = PgmInfo::default();
        assert!(Plan::new(&any, &[]).is_err());
        assert!(Plan::new(&any, &[block(1, &[1, 2]), block(2, &[3])]).is_err());
        assert!(Plan::new(&any, &[block(u32::MAX, &[1, 2])]).is_err());
        for properties in [0x02, 0x09, 0x21] {
            let info = PgmInfo {
                properties: Some(properties),
                sectors: Vec::new(),
            };
            assert!(Plan::new(&info, &[block(0, &[1])]).is_err());
        }
    }
}

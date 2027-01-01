//! Flashing the mock slave, and slaves that behave like boot loaders.

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use xcp_proto::mock::{self, FLASH_BASE, FLASH_SECTOR, MockConfig, MockSlave, MockTransport};
use xcp_proto::pgm::{Block, Fault, Options, Step, flash};
use xcp_proto::{Transport, XcpMaster, cmd};

fn image() -> Vec<Block> {
    let bytes = |n: usize| (0..n).map(|i| (i * 7 + i / 256) as u8).collect();
    vec![
        // Over the border of two sectors.
        Block {
            address: FLASH_BASE + FLASH_SECTOR - 100,
            data: bytes(1500),
        },
        Block {
            address: FLASH_BASE + 5 * FLASH_SECTOR,
            data: bytes(9),
        },
    ]
}

/// A flashable slave whose answers can be changed on their way.
struct Wire {
    slave: Arc<Mutex<MockSlave>>,
    replies: VecDeque<Vec<u8>>,
    sent: Arc<Mutex<Vec<Vec<u8>>>>,
    #[allow(clippy::type_complexity)]
    twist: Box<dyn FnMut(&[u8], Vec<u8>) -> Vec<Vec<u8>> + Send>,
}

impl Transport for Wire {
    fn send(&mut self, p: &[u8]) -> io::Result<()> {
        self.sent.lock().unwrap().push(p.to_vec());
        let reply = self.slave.lock().unwrap().handle(p);
        self.replies.extend((self.twist)(p, reply));
        Ok(())
    }
    fn recv(&mut self, _: Duration) -> io::Result<Option<Vec<u8>>> {
        Ok(self.replies.pop_front())
    }
    fn describe(&self) -> String {
        "wire".into()
    }
}

struct Rig {
    m: XcpMaster,
    slave: Arc<Mutex<MockSlave>>,
    sent: Arc<Mutex<Vec<Vec<u8>>>>,
}

fn rig(cfg: MockConfig, twist: impl FnMut(&[u8], Vec<u8>) -> Vec<Vec<u8>> + Send + 'static) -> Rig {
    let slave = Arc::new(Mutex::new(MockSlave::flashable(cfg)));
    let sent = Arc::new(Mutex::new(Vec::new()));
    let mut m = XcpMaster::new(Box::new(Wire {
        slave: slave.clone(),
        replies: VecDeque::new(),
        sent: sent.clone(),
        twist: Box::new(twist),
    }));
    m.connect().unwrap();
    Rig { m, slave, sent }
}

fn assert_flashed(slave: &Mutex<MockSlave>) {
    let slave = slave.lock().unwrap();
    let mut want = vec![0; slave.flash().len()];
    for sector in [0, 1, 5] {
        let at = sector * FLASH_SECTOR as usize;
        want[at..at + FLASH_SECTOR as usize].fill(0xFF);
    }
    for b in image() {
        let at = (b.address - FLASH_BASE) as usize;
        want[at..at + b.data.len()].copy_from_slice(&b.data);
    }
    assert!(slave.flash() == want, "the flash is not the image");
}

#[test]
fn erases_programs_verifies_and_restarts() {
    for (max_cto, big_endian) in [(64, false), (8, true)] {
        let cfg = MockConfig {
            max_cto,
            big_endian,
            ..Default::default()
        };
        let mut r = rig(cfg, |_, reply| vec![reply]);
        let mut steps = Vec::new();
        let outcome = flash(&mut r.m, &image(), Options::default(), &mut |p| {
            assert!(p.done <= p.total);
            steps.push(p.step);
            true
        })
        .unwrap();
        assert!(outcome.verified);
        steps.dedup();
        assert_eq!(steps, [Step::Erase, Step::Program, Step::Verify]);
        assert!(!r.m.is_connected());
        assert_flashed(&r.slave);
        assert_eq!(
            r.sent.lock().unwrap().last().unwrap(),
            &[cmd::PROGRAM_RESET]
        );
    }
}

#[test]
fn a_boot_loader_may_be_busy_slow_silent_and_without_sector_info() {
    let mut busy = 3;
    let mut r = rig(MockConfig::default(), move |c, reply| match c[0] {
        cmd::PROGRAM_START if busy > 0 => {
            busy -= 1;
            vec![vec![0xFE, 0x10]]
        }
        cmd::PROGRAM_CLEAR => vec![vec![0xFD, 5], vec![0xFD, 5], reply],
        cmd::GET_PGM_PROCESSOR_INFO => vec![vec![0xFE, 0x20]],
        cmd::PROGRAM_RESET => vec![],
        _ => vec![reply],
    });
    // Whole sectors, as this slave erases nothing else.
    let whole = [Block {
        address: FLASH_BASE,
        data: vec![0x5A; FLASH_SECTOR as usize],
    }];
    let outcome = flash(&mut r.m, &whole, Options::default(), &mut |_| true).unwrap();
    assert!(outcome.verified && !r.m.is_connected());
    assert!(r.slave.lock().unwrap().flash()[..4096] == whole[0].data);
}

#[test]
fn unreadable_flash_is_reported_and_not_called_verified() {
    let mut r = rig(MockConfig::default(), |c, reply| match c[0] {
        cmd::UPLOAD | cmd::SHORT_UPLOAD => vec![vec![0xFE, 0x24]],
        _ => vec![reply],
    });
    let outcome = flash(&mut r.m, &image(), Options::default(), &mut |_| true).unwrap();
    assert!(!outcome.verified && outcome.unreadable.is_some());
    assert_flashed(&r.slave);
}

#[test]
fn a_wrong_byte_is_found_and_the_server_is_not_restarted() {
    let mut r = rig(MockConfig::default(), |c, mut reply| {
        if c[0] == cmd::UPLOAD {
            reply[3] ^= 1;
        }
        vec![reply]
    });
    let e = flash(&mut r.m, &image(), Options::default(), &mut |_| true).unwrap_err();
    let first = image()[0].address + 2;
    assert!(matches!(e.fault, Fault::Mismatch { address } if address == first));
    assert!(e.erased && r.m.is_connected());
    let sent = r.sent.lock().unwrap();
    assert!(sent.iter().all(|c| c[0] != cmd::PROGRAM_RESET));
}

#[test]
fn what_cannot_be_flashed_is_refused_before_anything_changes() {
    let changes = |r: &Rig| {
        let sent = r.sent.lock().unwrap();
        sent.iter()
            .any(|c| (cmd::PROGRAM..=cmd::PROGRAM_START).contains(&c[0]))
    };
    // Outside the flash.
    let mut r = rig(MockConfig::default(), |_, reply| vec![reply]);
    let ram = [Block {
        address: mock::BASE,
        data: vec![1],
    }];
    let e = flash(&mut r.m, &ram, Options::default(), &mut |_| true).unwrap_err();
    assert!(matches!(e.fault, Fault::Refused(_)) && !e.erased && !changes(&r));

    // Locked.
    let mut r = rig(MockConfig::default(), |c, mut reply| {
        if c[0] == cmd::GET_STATUS {
            reply[2] |= 0x10;
        }
        vec![reply]
    });
    let e = flash(&mut r.m, &image(), Options::default(), &mut |_| true).unwrap_err();
    assert!(e.to_string().contains("seed and key") && !changes(&r));

    // Without PGM.
    let mut m = XcpMaster::new(Box::new(MockTransport::new(MockConfig::default())));
    assert!(!m.connect().unwrap().supports_pgm());
    let e = flash(&mut m, &image(), Options::default(), &mut |_| true).unwrap_err();
    assert!(matches!(e.fault, Fault::Refused(_)));
}

#[test]
fn a_cancelled_run_can_be_repeated() {
    let mut r = rig(MockConfig::default(), |_, reply| vec![reply]);
    let e = flash(&mut r.m, &image(), Options::default(), &mut |p| {
        p.step == Step::Erase || p.done == 0
    })
    .unwrap_err();
    assert!(matches!(e.fault, Fault::Cancelled) && e.erased);
    flash(&mut r.m, &image(), Options::default(), &mut |_| true).unwrap();
    assert_flashed(&r.slave);
}

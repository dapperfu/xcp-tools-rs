//! Frames between two ports of Vector's virtual CAN channels. Where the
//! Vector driver is not installed there is nothing to test.

#![cfg(windows)]

use std::time::{Duration, Instant};

use xcp_host::vector::Connection;

const SOON: Duration = Duration::from_secs(2);
const SILENCE: Duration = Duration::from_millis(100);

#[test]
fn frames_on_the_virtual_channels() {
    let mut ecu = match Connection::open(1) {
        Ok(ecu) => ecu,
        Err(e) => return println!("skipped: {e}"),
    };
    let mut master = Connection::open(1).unwrap();
    Connection::open(2).unwrap();

    // Identifiers that no XCP master uses, as one may be running.
    for (id, extended, data) in [
        (0x6A5, false, &[1u8, 2, 3][..]),
        (0x6A5, true, &[1, 2, 3, 4, 5, 6, 7, 8]),
        (0x1234_5678, true, &[]),
    ] {
        master.send(id, extended, data).unwrap();
        let frame = loop {
            let frame = ecu.recv(SOON).unwrap().expect("no frame");
            if frame.id == id {
                break frame;
            }
        };
        assert_eq!((frame.extended, &frame.data[..]), (extended, data));
    }

    // The sender does not receive its own frames.
    let end = Instant::now() + SILENCE;
    while let Some(frame) = master
        .recv(end.saturating_duration_since(Instant::now()))
        .unwrap()
    {
        assert!(![0x6A5, 0x1234_5678].contains(&frame.id), "{frame:?}");
    }
    let error = Connection::open(200).err().unwrap().to_string();
    assert!(error.contains("no such channel"), "{error}");
}

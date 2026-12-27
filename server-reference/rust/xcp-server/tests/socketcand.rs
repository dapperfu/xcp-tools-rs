//! The server on a bus of a stand-in for a socketcand server.

#![cfg(feature = "std")]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use xcp_server::hostcan::HostCan;
use xcp_server::{Config, NoClock, Region, Regions, Server};

fn expect(stream: &mut TcpStream, text: &str) {
    let mut got = vec![0; text.len()];
    stream.read_exact(&mut got).unwrap();
    assert_eq!(String::from_utf8_lossy(&got), text);
}

#[test]
fn answers_its_own_identifier_and_reports_a_lost_server() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let interface = format!("vcan0@test (can://{})", listener.local_addr().unwrap());
    let master = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.write_all(b"< hi >").unwrap();
        expect(&mut stream, "< open vcan0 >");
        stream.write_all(b"< ok >").unwrap();
        expect(&mut stream, "< rawmode >");
        stream.write_all(b"< ok >").unwrap();
        // CONNECT on two other identifiers, then on the server's.
        for id in ["7E1", "000007E0", "7E0"] {
            let frame = format!("< frame {id} 1.000000 FF00 >");
            stream.write_all(frame.as_bytes()).unwrap();
        }
        // One response: positive, CTO and DTO of 8 bytes.
        expect(&mut stream, "< send 7E1 8 FF ");
        let mut rest = [0; 22];
        stream.read_exact(&mut rest).unwrap();
        assert!(rest.ends_with(b" >"), "{}", String::from_utf8_lossy(&rest));
        stream
            .set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        assert!(stream.read(&mut rest).is_err(), "a second response");
    });

    let mut can = HostCan::open(&interface, 0x7E0, 0x7E1).unwrap();
    static REGIONS: [Region; 0] = [];
    // SAFETY: no memory is accessible.
    let memory = unsafe { Regions::new(&REGIONS) };
    let mut server: Server<_, _, 8, 8, 1, 1, 1> = Server::new(Config::new("test"), memory, NoClock);
    let start = Instant::now();
    let error = loop {
        assert!(start.elapsed() < Duration::from_secs(10));
        if let Err(e) = can.poll(&mut server, Duration::from_millis(5)) {
            break e;
        }
    };
    assert!(server.is_connected());
    println!("{error}");
    master.join().unwrap();
}

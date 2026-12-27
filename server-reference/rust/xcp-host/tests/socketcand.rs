//! A connection against a stand-in for the server.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use xcp_host::socketcand::{Connection, Target};

const SOON: Duration = Duration::from_secs(5);

fn expect(stream: &mut TcpStream, text: &str) {
    let mut got = vec![0; text.len()];
    stream.read_exact(&mut got).unwrap();
    assert_eq!(String::from_utf8_lossy(&got), text);
}

fn serve(run: impl FnOnce(TcpStream) + Send + 'static) -> (Target, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let thread = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.write_all(b"< hi >").unwrap();
        run(stream);
    });
    let bus = "vcan0".into();
    (Target { bus, address }, thread)
}

#[test]
fn frames_both_ways() {
    let (target, server) = serve(|mut stream| {
        expect(&mut stream, "< open vcan0 >");
        stream.write_all(b"< ok >").unwrap();
        expect(&mut stream, "< rawmode >");
        // The first frame comes with the confirmation, the second in parts,
        // and what is not a classic frame between them.
        stream
            .write_all(b"< ok >< frame 7E0 1.000000 FF00 >< fdframe 7E0 00 1.0 01 >")
            .unwrap();
        stream.write_all(b"< error x >\n< frame 0000").unwrap();
        thread::sleep(Duration::from_millis(50));
        stream.write_all(b"07E0 1.000000 AA >").unwrap();
        expect(&mut stream, "< send 7E1 2 FF 0A >< send 000007E1 0 >");
    });
    let mut can = Connection::open(&target).unwrap();
    let frame = can.recv(SOON).unwrap().unwrap();
    assert_eq!(
        (frame.id, frame.extended, frame.data),
        (0x7E0, false, vec![0xFF, 0])
    );
    let frame = can.recv(SOON).unwrap().unwrap();
    assert_eq!(
        (frame.id, frame.extended, frame.data),
        (0x7E0, true, vec![0xAA])
    );
    assert_eq!(can.recv(Duration::ZERO).unwrap(), None);
    can.send(0x7E1, false, &[0xFF, 0x0A]).unwrap();
    can.send(0x7E1, true, &[]).unwrap();
    server.join().unwrap();
    assert_eq!(can.recv(SOON).unwrap_err().kind(), ErrorKind::UnexpectedEof);
}

#[test]
fn a_refused_bus_is_an_error() {
    let (target, server) = serve(|mut stream| {
        expect(&mut stream, "< open vcan0 >");
        stream.write_all(b"< error could not open bus >").unwrap();
    });
    let error = Connection::open(&target).err().unwrap().to_string();
    assert!(error.contains("could not open bus"), "{error}");
    assert!(error.contains("vcan0"), "{error}");
    server.join().unwrap();
}

//! CAN over TCP with the socketcand protocol in raw mode. On Windows this is
//! the way to a CAN bus through `vcan-gateway` of the vcan-rs project; it
//! works as well with the `socketcand` daemon of a Linux computer.
//!
//! The server greets with `< hi >`; the client sends `< open BUS >` and
//! `< rawmode >`, each answered with `< ok >`. From then on
//! `< send ID LEN B0 B1 .. >` transmits a frame and
//! `< frame ID SECONDS.MICROS B0B1.. >` is a received one. Identifiers are
//! hexadecimal, with 8 digits when they are extended.

use std::fmt::Write as _;
use std::io::{self, ErrorKind, Read, Write as _};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use crate::poll;

/// Where `vcan-gateway` listens. The `socketcand` daemon uses port 29536,
/// which is the broker's own port in vcan-rs.
pub const DEFAULT_ADDRESS: &str = "127.0.0.1:29537";
const DEFAULT_PORT: &str = "29537";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a send may wait for a server that does not read.
const SEND_TIMEOUT: Duration = Duration::from_millis(500);
/// Longest element. A received CAN FD frame has about 180 characters.
const MAX_ELEMENT: usize = 1024;

/// A CAN bus behind a socketcand server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// The interface's name at the server.
    pub bus: String,
    /// `host:port` of the server.
    pub address: String,
}

impl Target {
    /// Reads `BUS@HOST[:PORT]`, or the text that "Copy socketcand" of
    /// vcan-rs gives: `vcan0@vcan-rs (can://127.0.0.1:29537)`. `None` for a
    /// name without `@`, which is a local interface.
    pub fn parse(text: &str) -> Option<Self> {
        let (bus, server) = text.trim().split_once('@')?;
        let address = match server.split_once("can://") {
            Some((_, url)) => url.trim_end_matches([')', '/', ' ']),
            None => server,
        };
        let address = address.trim();
        let has_port = address
            .rsplit_once(':')
            .is_some_and(|(host, _)| !host.contains(':') || host.ends_with(']'));
        let address = if has_port {
            address.to_string()
        } else {
            format!("{address}:{DEFAULT_PORT}")
        };
        Some(Self {
            bus: bus.trim().to_string(),
            address,
        })
    }

    /// Interface `bus` of the vcan-rs gateway on this computer.
    pub fn local(bus: &str) -> Self {
        Self {
            bus: bus.trim().to_string(),
            address: DEFAULT_ADDRESS.to_string(),
        }
    }
}

/// A received classic CAN frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub id: u32,
    pub extended: bool,
    pub data: Vec<u8>,
}

/// An open bus.
pub struct Connection {
    stream: TcpStream,
    rx: Vec<u8>,
    /// Why nothing more can be sent. A partly sent command cannot be resumed.
    failed: Option<ErrorKind>,
}

fn invalid(text: impl Into<String>) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, text.into())
}

impl Connection {
    /// Connects to the server and opens the bus.
    pub fn open(target: &Target) -> io::Result<Self> {
        if target.bus.is_empty()
            || !target
                .bus
                .bytes()
                .all(|b| b.is_ascii_graphic() && b != b'>')
        {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                format!("invalid CAN interface name {:?}", target.bus),
            ));
        }
        let context = |e: io::Error| {
            io::Error::new(
                e.kind(),
                format!(
                    "socketcand at {}, interface {}: {e}",
                    target.address, target.bus
                ),
            )
        };
        Self::handshake(target).map_err(context)
    }

    fn handshake(target: &Target) -> io::Result<Self> {
        let mut last = io::Error::new(ErrorKind::NotFound, "host not found");
        let mut stream = None;
        for address in target.address.to_socket_addrs()? {
            match TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
                Ok(s) => {
                    stream = Some(s);
                    break;
                }
                Err(e) => last = e,
            }
        }
        let Some(stream) = stream else {
            return Err(io::Error::new(
                last.kind(),
                format!("no server ({last}); is vcan-gateway running?"),
            ));
        };
        stream.set_nodelay(true)?;
        stream.set_nonblocking(true)?;
        let mut connection = Self {
            stream,
            rx: Vec::new(),
            failed: None,
        };
        connection.expect("hi")?;
        connection.write(&format!("< open {} >", target.bus))?;
        connection.expect("ok")?;
        connection.write("< rawmode >")?;
        connection.expect("ok")?;
        Ok(connection)
    }

    fn expect(&mut self, answer: &str) -> io::Result<()> {
        let deadline = Instant::now() + CONNECT_TIMEOUT;
        match self.element(deadline)? {
            Some(text) if text == answer => Ok(()),
            Some(text) => Err(invalid(format!("the server answered \"{text}\""))),
            None => Err(io::Error::new(
                ErrorKind::TimedOut,
                "the server does not answer",
            )),
        }
    }

    /// Sends a frame of up to 8 bytes.
    pub fn send(&mut self, id: u32, extended: bool, data: &[u8]) -> io::Result<()> {
        let data = &data[..data.len().min(8)];
        let mut text = if extended {
            format!("< send {id:08X} {} ", data.len())
        } else {
            format!("< send {id:03X} {} ", data.len())
        };
        for byte in data {
            // Writing to a string cannot fail.
            let _ = write!(text, "{byte:02X} ");
        }
        text.push('>');
        self.write(&text)
    }

    fn write(&mut self, text: &str) -> io::Result<()> {
        if let Some(kind) = self.failed {
            return Err(kind.into());
        }
        let result = self.write_all(text.as_bytes());
        if let Err(e) = &result {
            self.failed = Some(e.kind());
        }
        result
    }

    fn write_all(&mut self, mut rest: &[u8]) -> io::Result<()> {
        while !rest.is_empty() {
            match self.stream.write(rest) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(n) => rest = &rest[n..],
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    if !poll::writable(&self.stream, SEND_TIMEOUT) {
                        return Err(ErrorKind::TimedOut.into());
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Waits up to `timeout` for a classic CAN frame. An error means that
    /// the connection is lost.
    pub fn recv(&mut self, timeout: Duration) -> io::Result<Option<Frame>> {
        if let Some(kind) = self.failed {
            return Err(kind.into());
        }
        let deadline = Instant::now() + timeout;
        // Other elements are errors about single commands and CAN FD frames.
        while let Some(text) = self.element(deadline)? {
            if let Some(frame) = parse_frame(&text) {
                return Ok(Some(frame));
            }
        }
        Ok(None)
    }

    /// The text of the next `< .. >`.
    fn element(&mut self, deadline: Instant) -> io::Result<Option<String>> {
        loop {
            if let Some(end) = self.rx.iter().position(|b| *b == b'>') {
                let element: Vec<u8> = self.rx.drain(..=end).collect();
                let text = String::from_utf8_lossy(&element[..end]);
                let text = text.trim_start();
                let text = text
                    .strip_prefix('<')
                    .ok_or_else(|| invalid("the server does not speak socketcand"))?;
                return Ok(Some(text.trim().to_string()));
            }
            if self.rx.len() > MAX_ELEMENT {
                return Err(invalid("the server does not speak socketcand"));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if !poll::readable([Some(&self.stream)], left)?[0] {
                if Instant::now() < deadline {
                    continue; // interrupted
                }
                return Ok(None);
            }
            let mut chunk = [0; 4096];
            match self.stream.read(&mut chunk) {
                Ok(0) => {
                    return Err(io::Error::new(
                        ErrorKind::UnexpectedEof,
                        "the socketcand server closed the connection",
                    ));
                }
                Ok(n) => self.rx.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                Err(e) => return Err(e),
            }
        }
    }
}

/// `frame ID SECONDS.MICROS DATA`; the data bytes may be separated.
fn parse_frame(text: &str) -> Option<Frame> {
    let mut words = text.split_ascii_whitespace();
    if words.next() != Some("frame") {
        return None;
    }
    let id = words.next()?;
    words.next()?;
    let digits = words
        .flat_map(str::chars)
        .map(|c| c.to_digit(16))
        .collect::<Option<Vec<u32>>>()?;
    if digits.len() % 2 != 0 || digits.len() > 16 {
        return None;
    }
    Some(Frame {
        id: u32::from_str_radix(id, 16).ok()?,
        extended: id.len() == 8,
        data: digits
            .chunks_exact(2)
            .map(|pair| (pair[0] << 4 | pair[1]) as u8)
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets() {
        let target = |bus: &str, address: &str| {
            Some(Target {
                bus: bus.into(),
                address: address.into(),
            })
        };
        assert_eq!(Target::parse("vcan0"), None);
        assert_eq!(
            Target::parse("vcan0@vcan-rs (can://127.0.0.1:29537)"),
            target("vcan0", "127.0.0.1:29537")
        );
        assert_eq!(Target::parse("can1@pi"), target("can1", "pi:29537"));
        assert_eq!(Target::parse(" can1@pi:29536 "), target("can1", "pi:29536"));
        assert_eq!(Target::parse("can0@[::1]:7"), target("can0", "[::1]:7"));
        assert_eq!(Target::parse("can0@[::1]"), target("can0", "[::1]:29537"));
    }

    #[test]
    fn frames() {
        let frame = parse_frame("frame 7E0 23.424242 FF00").unwrap();
        assert_eq!((frame.id, frame.extended), (0x7E0, false));
        assert_eq!(frame.data, [0xFF, 0]);
        let frame = parse_frame("frame 000007E0 23.424242 12 03").unwrap();
        assert!(frame.extended);
        assert_eq!(frame.data, [0x12, 0x03]);
        assert_eq!(parse_frame("frame 7E0 23.424242").unwrap().data, []);
        for bad in [
            "ok",
            "frame 7E0",
            "frame 7E0 1.0 F",
            "frame 7E0 1.0 XY",
            "frame G 1.0 00",
        ] {
            assert_eq!(parse_frame(bad), None, "{bad}");
        }
    }
}

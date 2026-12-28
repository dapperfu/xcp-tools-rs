//! XCP on Ethernet for hosts: TCP and UDP on the same port
//! (`xcp_posix.c` of the C server), and a monotonic clock.
//!
//! A frame is `LEN u16 LE | CTR u16 LE | packet`. The counter of the frames
//! the server sends counts responses and DAQ packets together. One master is
//! served at a time: the newest TCP connection wins, and on UDP only a
//! CONNECT moves the session to another peer.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use xcp_host::poll;
use xcp_wire::cmd;

use crate::frame::{self, Deframer};
use crate::{Clock, Transmit, Xcp};

/// Asks Windows for waits of 1 ms, for a raster of 10 ms or so: it rounds
/// them up to 15.6 ms otherwise. Does nothing elsewhere.
pub fn fine_timer() {
    #[cfg(windows)]
    {
        #[link(name = "winmm")]
        unsafe extern "system" {
            fn timeBeginPeriod(period_ms: u32) -> u32;
        }
        // SAFETY: a plain call; Windows undoes it when the process ends.
        unsafe { timeBeginPeriod(1) };
    }
}

/// Microseconds of the monotonic clock since the first timestamp.
#[derive(Clone, Copy, Debug, Default)]
pub struct MonotonicClock;

impl Clock for MonotonicClock {
    fn timestamp(&mut self) -> u32 {
        static START: OnceLock<Instant> = OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_micros() as u32
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Link {
    None,
    Udp,
    Tcp,
}

/// The transmit side of [`Ethernet`]: sends to the master that is connected.
pub struct Sender {
    udp: UdpSocket,
    tcp: Option<TcpStream>,
    active: Link,
    udp_peer: Option<SocketAddr>,
    ctr: u16,
    buf: Vec<u8>,
}

impl Transmit for Sender {
    fn send(&mut self, packet: &[u8]) {
        self.buf.resize(frame::HEADER + packet.len(), 0);
        frame::frame(&mut self.buf, packet, &mut self.ctr);
        match self.active {
            Link::Udp => {
                if let Some(peer) = self.udp_peer {
                    let _ = self.udp.send_to(&self.buf, peer);
                }
            }
            Link::Tcp => {
                let Some(tcp) = self.tcp.as_mut() else { return };
                let mut rest = &self.buf[..];
                while !rest.is_empty() {
                    match tcp.write(rest) {
                        Ok(n) => rest = &rest[n..],
                        Err(e) if e.kind() == ErrorKind::Interrupted => {}
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            if !poll::writable(tcp, Duration::from_millis(100)) {
                                return; // the master is not reading: drop
                            }
                        }
                        Err(_) => return,
                    }
                }
            }
            Link::None => {}
        }
    }
}

/// The server's sockets.
pub struct Ethernet {
    listener: TcpListener,
    rx: Deframer<255>,
    sender: Sender,
}

impl Ethernet {
    /// Binds UDP and TCP port `port` on every interface
    /// (`xcp_posix_init()`).
    pub fn bind(port: u16) -> io::Result<Self> {
        let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, port));
        let udp = UdpSocket::bind(addr)?;
        let listener = TcpListener::bind(addr)?;
        udp.set_nonblocking(true)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            rx: Deframer::new(),
            sender: Sender {
                udp,
                tcp: None,
                active: Link::None,
                udp_peer: None,
                ctr: 0,
                buf: Vec::new(),
            },
        })
    }

    /// The transmit side, for [`Server::event`](crate::Server::event).
    pub fn sender(&mut self) -> &mut Sender {
        &mut self.sender
    }

    fn tcp_drop(&mut self, server: &mut dyn Xcp) {
        self.sender.tcp = None;
        if self.sender.active == Link::Tcp {
            self.sender.active = Link::None;
            server.disconnect();
        }
    }

    /// Waits up to `timeout` for a command, a connection or a hang-up, and
    /// handles what is there (`xcp_posix_poll()`).
    pub fn poll(&mut self, server: &mut dyn Xcp, timeout: Duration) -> io::Result<()> {
        let tcp = self.sender.tcp.as_ref();
        let [udp_ready, connection, tcp_ready] = poll::readable(
            [
                Some(&self.sender.udp),
                Some(&self.listener),
                tcp.map(|t| t as &dyn poll::Socket),
            ],
            timeout,
        )?;

        if udp_ready {
            self.poll_udp(server);
        }

        if connection {
            if let Ok((stream, _)) = self.listener.accept() {
                self.tcp_drop(server); // the newest master wins
                let _ = stream.set_nonblocking(true);
                let _ = stream.set_nodelay(true);
                self.sender.tcp = Some(stream);
                self.rx.reset();
            }
        }

        if tcp_ready {
            self.poll_tcp(server);
        }
        Ok(())
    }

    fn poll_udp(&mut self, server: &mut dyn Xcp) {
        let max_cto = server.max_cto();
        let mut buf = [0u8; 255 + frame::HEADER + 64];
        let Ok((n, from)) = self
            .sender
            .udp
            .recv_from(&mut buf[..max_cto + frame::HEADER + 64])
        else {
            return;
        };
        // A datagram carries one or more complete frames.
        for packet in frame::datagram(&buf[..n], max_cto) {
            if self.sender.active == Link::Tcp && packet[0] != cmd::CONNECT {
                break; // the TCP session owns the server
            }
            if self.sender.active != Link::Udp || self.sender.udp_peer != Some(from) {
                // Only CONNECT may move the session to a new UDP peer.
                if server.is_connected() && packet[0] != cmd::CONNECT {
                    break;
                }
                self.sender.udp_peer = Some(from);
                self.sender.active = Link::Udp;
            }
            server.command(packet, &mut self.sender);
        }
    }

    fn poll_tcp(&mut self, server: &mut dyn Xcp) {
        let mut buf = [0u8; 512];
        let Some(tcp) = self.sender.tcp.as_mut() else {
            return;
        };
        match tcp.read(&mut buf) {
            Ok(0) => self.tcp_drop(server),
            Ok(n) => {
                if self.sender.active != Link::Tcp {
                    if self.sender.active == Link::Udp {
                        server.disconnect();
                    }
                    self.sender.active = Link::Tcp;
                }
                let max_cto = server.max_cto();
                let sender = &mut self.sender;
                self.rx.feed(&buf[..n], |packet| {
                    if packet.len() <= max_cto {
                        server.command(packet, sender);
                    }
                });
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
            Err(_) => self.tcp_drop(server),
        }
    }
}

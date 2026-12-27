//! XCP on CAN through a socketcand server (`xcp_socketcand.c` of the C
//! server), for hosts without SocketCAN: on Windows, `vcan-gateway` of the
//! vcan-rs project. One packet per classic CAN frame, as with
//! SocketCAN.

use std::io;
use std::time::{Duration, Instant};

use xcp_host::socketcand::Connection;
pub use xcp_host::socketcand::Target;

use crate::{Transmit, Xcp};

/// Largest standard identifier.
const STANDARD: u32 = 0x7FF;

/// The transmit side of [`SocketCand`].
pub struct Sender {
    connection: Connection,
    res_id: u32,
}

impl Transmit for Sender {
    fn send(&mut self, packet: &[u8]) {
        // A lost connection is reported by the next poll.
        let _ = self
            .connection
            .send(self.res_id, self.res_id > STANDARD, packet);
    }
}

/// A CAN bus of a socketcand server.
pub struct SocketCand {
    sender: Sender,
    cmd_id: u32,
}

impl SocketCand {
    /// Opens the bus. Frames with identifier `cmd_id` are commands; the
    /// server sends on `res_id`. An identifier above 0x7FF is extended.
    pub fn open(target: &Target, cmd_id: u32, res_id: u32) -> io::Result<Self> {
        Ok(Self {
            sender: Sender {
                connection: Connection::open(target)?,
                res_id,
            },
            cmd_id,
        })
    }

    /// The transmit side, for [`Server::event`](crate::Server::event).
    pub fn sender(&mut self) -> &mut Sender {
        &mut self.sender
    }

    /// Waits up to `timeout` for a command frame and runs it. An error means
    /// that the connection is lost.
    pub fn poll(&mut self, server: &mut dyn Xcp, timeout: Duration) -> io::Result<()> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Some(frame) = self.sender.connection.recv(left)? else {
                return Ok(());
            };
            if frame.id == self.cmd_id
                && frame.extended == (self.cmd_id > STANDARD)
                && !frame.data.is_empty()
            {
                server.command(&frame.data, &mut self.sender);
                return Ok(());
            }
        }
    }
}

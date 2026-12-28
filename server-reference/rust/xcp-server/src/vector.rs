//! XCP on CAN on a virtual channel of the Vector driver (Windows;
//! `xcp_vector.c` of the C server), for a master such as CANape on the same
//! PC. One packet per classic CAN frame, as with SocketCAN.

use std::io;
use std::time::{Duration, Instant};

use xcp_host::vector::Connection;
pub use xcp_host::vector::channel;

use crate::{Transmit, Xcp};

/// Largest standard identifier.
const STANDARD: u32 = 0x7FF;

/// The transmit side of [`VectorCan`].
pub struct Sender {
    connection: Connection,
    res_id: u32,
}

impl Transmit for Sender {
    fn send(&mut self, packet: &[u8]) {
        let _ = self
            .connection
            .send(self.res_id, self.res_id > STANDARD, packet);
    }
}

/// A virtual CAN channel of the Vector driver.
pub struct VectorCan {
    sender: Sender,
    cmd_id: u32,
}

impl VectorCan {
    /// Opens virtual channel `channel`, counted from 1. Frames with
    /// identifier `cmd_id` are commands; the server sends on `res_id`. An
    /// identifier above 0x7FF is extended.
    pub fn open(channel: u8, cmd_id: u32, res_id: u32) -> io::Result<Self> {
        Ok(Self {
            sender: Sender {
                connection: Connection::open(channel)?,
                res_id,
            },
            cmd_id,
        })
    }

    /// The transmit side, for [`Server::event`](crate::Server::event).
    pub fn sender(&mut self) -> &mut Sender {
        &mut self.sender
    }

    /// Waits up to `timeout` for a command frame and runs it.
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

//! XCP on CAN on a PC, by the name of the interface: a local Linux SocketCAN
//! interface, or a bus of a socketcand server.

use std::io;
use std::time::Duration;

#[cfg(target_os = "linux")]
use crate::socketcan::SocketCan;
use crate::socketcand::{SocketCand, Target};
use crate::{Transmit, Xcp};

/// A CAN interface of the PC.
pub enum HostCan {
    /// A local interface (Linux).
    #[cfg(target_os = "linux")]
    SocketCan(SocketCan),
    /// A bus of a socketcand server.
    SocketCand(SocketCand),
}

impl HostCan {
    /// Opens `interface`:
    ///
    /// - `vcan0`: on Linux the SocketCAN interface, elsewhere that interface
    ///   of the vcan-rs gateway on this computer;
    /// - `vcan0@host:port`, or the text that "Copy socketcand" of vcan-rs
    ///   gives: a bus of that socketcand server.
    pub fn open(interface: &str, cmd_id: u32, res_id: u32) -> io::Result<Self> {
        let target = match Target::parse(interface) {
            Some(target) => target,
            #[cfg(target_os = "linux")]
            None => return SocketCan::open(interface, cmd_id, res_id).map(Self::SocketCan),
            #[cfg(not(target_os = "linux"))]
            None => Target::local(interface),
        };
        SocketCand::open(&target, cmd_id, res_id).map(Self::SocketCand)
    }

    /// The transmit side, for [`Server::event`](crate::Server::event).
    pub fn sender(&mut self) -> &mut dyn Transmit {
        match self {
            #[cfg(target_os = "linux")]
            Self::SocketCan(can) => can.sender(),
            Self::SocketCand(can) => can.sender(),
        }
    }

    /// Waits up to `timeout` for a command frame and runs it.
    pub fn poll(&mut self, server: &mut dyn Xcp, timeout: Duration) -> io::Result<()> {
        match self {
            #[cfg(target_os = "linux")]
            Self::SocketCan(can) => can.poll(server, timeout),
            Self::SocketCand(can) => can.poll(server, timeout),
        }
    }
}

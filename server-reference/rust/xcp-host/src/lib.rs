//! What an XCP server and an XCP master on a PC share, on Unix and Windows:
//! waiting on sockets ([`poll`]) and CAN over the network with the
//! socketcand protocol ([`socketcand`]). On Windows also the virtual CAN
//! channels of the Vector driver (`vector`).

pub mod poll;
pub mod socketcand;
#[cfg(windows)]
pub mod vector;

//! XCP master (client) protocol implementation.
//!
//! * [`transport`] – TCP / UDP / serial transports and framing
//! * [`master`] – command layer (CONNECT, UPLOAD, DOWNLOAD, DAQ commands...)
//! * [`daq`] – DAQ list planning and DTO stream decoding
//! * [`mock`] – an in-process XCP slave used for tests and the GUI simulator

pub mod daq;
pub mod master;
pub mod mock;
#[cfg(feature = "host")]
pub mod socketcan;
pub mod transport;

pub use daq::{DaqDecoder, DaqPlan, DaqSample, DaqSignal};
pub use master::{ConnectInfo, DaqEventInfo, DaqInfo, XcpError, XcpMaster, cmd, pid};
#[cfg(feature = "host")]
pub use socketcan::SocketCan;
#[cfg(feature = "host")]
pub use transport::SerialTransport;
pub use transport::{CanTransport, Framing, TcpTransport, Transport, UdpTransport};
/// The packets of the protocol, shared with the Rust server.
pub use xcp_wire as wire;

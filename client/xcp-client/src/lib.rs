//! The XCP client as a library: connections to servers ([`session`]) and the
//! screens ([`ui`]). The program `xcp-client` runs them on the interfaces of
//! this computer. Without the `desktop` feature the same code runs in a web
//! page, where the program around it provides the transport.

pub mod flash;
mod flash_ui;
#[cfg(feature = "desktop")]
pub mod host;
pub mod image;
#[cfg(feature = "desktop")]
pub mod mdf;
#[cfg(feature = "desktop")]
mod record;
#[cfg(not(feature = "desktop"))]
#[path = "no_record.rs"]
mod record;
pub mod session;
pub mod ui;

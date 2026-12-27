//! CAN interfaces of the PC for XCP on CAN: Linux SocketCAN, or a bus of a
//! socketcand server, such as `vcan-gateway` of vcan-rs on Windows.
//!
//! One XCP packet per classic CAN frame. Default ids in the server contract
//! are command `0x7E0` and response `0x7E1`.

use crate::transport::{CanDriver, CanFrame};
use std::io;
use std::time::Duration;
use xcp_host::socketcand::{Connection, Target};

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::ffi::CString;
    use std::os::fd::RawFd;

    pub struct SocketCan {
        fd: RawFd,
    }

    impl SocketCan {
        pub fn open(ifname: &str) -> io::Result<Self> {
            let fd = unsafe { libc::socket(libc::AF_CAN, libc::SOCK_RAW, libc::CAN_RAW) };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let name =
                CString::new(ifname).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
            let mut req: libc::ifreq = unsafe { std::mem::zeroed() };
            let bytes = name.as_bytes_with_nul();
            if bytes.len() > req.ifr_name.len() {
                unsafe { libc::close(fd) };
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "interface name too long",
                ));
            }
            for (i, b) in bytes.iter().enumerate() {
                req.ifr_name[i] = *b as libc::c_char;
            }
            if unsafe { libc::ioctl(fd, libc::SIOCGIFINDEX, &mut req) } < 0 {
                let err = io::Error::last_os_error();
                unsafe { libc::close(fd) };
                return Err(err);
            }
            let mut addr: libc::sockaddr_can = unsafe { std::mem::zeroed() };
            addr.can_family = libc::AF_CAN as _;
            addr.can_ifindex = unsafe { req.ifr_ifru.ifru_ifindex };
            let rc = unsafe {
                libc::bind(
                    fd,
                    &addr as *const _ as *const libc::sockaddr,
                    std::mem::size_of::<libc::sockaddr_can>() as _,
                )
            };
            if rc < 0 {
                let err = io::Error::last_os_error();
                unsafe { libc::close(fd) };
                return Err(err);
            }
            Ok(Self { fd })
        }
    }

    impl Drop for SocketCan {
        fn drop(&mut self) {
            unsafe { libc::close(self.fd) };
        }
    }

    impl CanDriver for SocketCan {
        fn send(&mut self, frame: &CanFrame) -> io::Result<()> {
            let mut raw: libc::can_frame = unsafe { std::mem::zeroed() };
            raw.can_id = frame.id;
            if frame.extended {
                raw.can_id |= libc::CAN_EFF_FLAG;
            }
            let n = frame.data.len().min(8);
            raw.can_dlc = n as u8;
            raw.data[..n].copy_from_slice(&frame.data[..n]);
            let rc = unsafe {
                libc::write(
                    self.fd,
                    &raw as *const _ as *const _,
                    std::mem::size_of::<libc::can_frame>(),
                )
            };
            if rc < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }

        fn recv(&mut self, timeout: Duration) -> io::Result<Option<CanFrame>> {
            let mut pfd = libc::pollfd {
                fd: self.fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
            let rc = unsafe { libc::poll(&mut pfd, 1, ms) };
            if rc == 0 {
                return Ok(None);
            }
            if rc < 0 {
                return Err(io::Error::last_os_error());
            }
            let mut raw: libc::can_frame = unsafe { std::mem::zeroed() };
            let n = unsafe {
                libc::read(
                    self.fd,
                    &mut raw as *mut _ as *mut _,
                    std::mem::size_of::<libc::can_frame>(),
                )
            };
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            let len = raw.can_dlc as usize;
            Ok(Some(CanFrame {
                id: raw.can_id & libc::CAN_EFF_MASK,
                extended: raw.can_id & libc::CAN_EFF_FLAG != 0,
                data: raw.data[..len.min(8)].to_vec(),
            }))
        }
    }
}

enum Driver {
    #[cfg(target_os = "linux")]
    Local(linux::SocketCan),
    Server(Connection),
}

/// A CAN interface.
pub struct SocketCan(Driver);

impl SocketCan {
    /// Opens `interface`:
    ///
    /// - `vcan0`: on Linux the SocketCAN interface, elsewhere that interface
    ///   of the vcan-rs gateway on this computer;
    /// - `vcan0@host:port`, or the text that "Copy socketcand" of vcan-rs
    ///   gives: a bus of that socketcand server.
    pub fn open(interface: &str) -> io::Result<Self> {
        let target = match Target::parse(interface) {
            Some(target) => target,
            #[cfg(target_os = "linux")]
            None => return Ok(Self(Driver::Local(linux::SocketCan::open(interface)?))),
            #[cfg(not(target_os = "linux"))]
            None => Target::local(interface),
        };
        Ok(Self(Driver::Server(Connection::open(&target)?)))
    }
}

impl CanDriver for SocketCan {
    fn send(&mut self, frame: &CanFrame) -> io::Result<()> {
        match &mut self.0 {
            #[cfg(target_os = "linux")]
            Driver::Local(can) => can.send(frame),
            Driver::Server(can) => can.send(frame.id, frame.extended, &frame.data),
        }
    }

    fn recv(&mut self, timeout: Duration) -> io::Result<Option<CanFrame>> {
        match &mut self.0 {
            #[cfg(target_os = "linux")]
            Driver::Local(can) => can.recv(timeout),
            Driver::Server(can) => Ok(can.recv(timeout)?.map(|frame| CanFrame {
                id: frame.id,
                extended: frame.extended,
                data: frame.data,
            })),
        }
    }
}

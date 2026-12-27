//! `poll()` for `std::net` sockets.

use std::io::{self, ErrorKind};
use std::time::Duration;

#[cfg(unix)]
mod sys {
    use std::os::fd::AsRawFd;

    pub use libc::{POLLERR, POLLHUP, POLLIN, POLLOUT, pollfd};

    pub trait Socket: AsRawFd {}
    impl<T: AsRawFd> Socket for T {}

    pub fn entry(socket: &dyn Socket, events: i16) -> pollfd {
        pollfd {
            fd: socket.as_raw_fd(),
            events,
            revents: 0,
        }
    }

    pub fn poll(fds: &mut [pollfd], timeout_ms: i32) -> i32 {
        // SAFETY: a valid slice of pollfds.
        unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout_ms) }
    }
}

#[cfg(windows)]
mod sys {
    use std::os::windows::io::{AsRawSocket, RawSocket};

    pub const POLLERR: i16 = 0x0001;
    pub const POLLHUP: i16 = 0x0002;
    pub const POLLOUT: i16 = 0x0010;
    pub const POLLIN: i16 = 0x0300;

    /// `WSAPOLLFD`
    #[repr(C)]
    #[allow(non_camel_case_types)]
    pub struct pollfd {
        pub fd: RawSocket,
        pub events: i16,
        pub revents: i16,
    }

    #[link(name = "ws2_32")]
    unsafe extern "system" {
        fn WSAPoll(fds: *mut pollfd, count: u32, timeout_ms: i32) -> i32;
    }

    pub trait Socket: AsRawSocket {}
    impl<T: AsRawSocket> Socket for T {}

    pub fn entry(socket: &dyn Socket, events: i16) -> pollfd {
        pollfd {
            fd: socket.as_raw_socket(),
            events,
            revents: 0,
        }
    }

    pub fn poll(fds: &mut [pollfd], timeout_ms: i32) -> i32 {
        // SAFETY: a valid slice of WSAPOLLFDs.
        unsafe { WSAPoll(fds.as_mut_ptr(), fds.len() as u32, timeout_ms) }
    }
}

pub use sys::Socket;

/// Whole milliseconds, rounded up so that a short wait does not become none.
fn millis(timeout: Duration) -> i32 {
    timeout.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32
}

fn check(rc: i32) -> io::Result<bool> {
    if rc >= 0 {
        return Ok(rc > 0);
    }
    let e = io::Error::last_os_error();
    if e.kind() == ErrorKind::Interrupted {
        Ok(false)
    } else {
        Err(e)
    }
}

/// Waits up to `timeout` until one of `sockets` can be read, has a
/// connection to accept, or was closed, and tells which.
pub fn readable<const N: usize>(
    sockets: [Option<&dyn Socket>; N],
    timeout: Duration,
) -> io::Result<[bool; N]> {
    let mut fds: Vec<_> = sockets
        .iter()
        .flatten()
        .map(|s| sys::entry(*s, sys::POLLIN))
        .collect();
    let mut ready = [false; N];
    if check(sys::poll(&mut fds, millis(timeout)))? {
        let present = sockets.iter().zip(&mut ready).filter(|(s, _)| s.is_some());
        for ((_, ready), fd) in present.zip(&fds) {
            *ready = fd.revents & (sys::POLLIN | sys::POLLHUP | sys::POLLERR) != 0;
        }
    }
    Ok(ready)
}

/// Waits up to `timeout` until `socket` takes more data.
pub fn writable(socket: &dyn Socket, timeout: Duration) -> bool {
    let mut fds = [sys::entry(socket, sys::POLLOUT)];
    sys::poll(&mut fds, millis(timeout)) > 0
}

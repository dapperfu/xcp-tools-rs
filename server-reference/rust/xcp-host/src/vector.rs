//! The virtual CAN channels of the Vector driver (Windows), through Vector's
//! XL Driver Library: the way to CANape, CANoe and CANalyzer on the same PC.
//!
//! The library, `vxlapi64.dll`, is loaded when a channel is opened, so a
//! program needs it neither to build nor to start. It is looked for beside
//! the program, in System32 and in the folder of an installed CANape.

use std::ffi::{CStr, c_char, c_int, c_long, c_uint, c_void};
use std::io::{self, ErrorKind};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::socketcand::Frame;

type Status = i16;

const SUCCESS: Status = 0;
const QUEUE_IS_EMPTY: Status = 10;
const HWTYPE_VIRTUAL: c_int = 1;
const BUS_TYPE_CAN: c_uint = 1;
/// `XL_INTERFACE_VERSION`: classic CAN events.
const INTERFACE_VERSION: c_uint = 3;
const INVALID_PORT: c_long = -1;
/// Events; a power of two.
const RX_QUEUE: c_uint = 4096;

const RECEIVE_MSG: u8 = 1;
const TRANSMIT_MSG: u8 = 10;
/// Error frame, remote frame, and the receipts of sent frames.
const NOT_DATA: u16 = 0x0001 | 0x0010 | 0x0040 | 0x0080;
const EXTENDED: u32 = 0x8000_0000;

/// `XLevent` with the CAN message of its union.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Event {
    tag: u8,
    channel: u8,
    trans_id: u16,
    port: u16,
    flags: u8,
    reserved: u8,
    time_stamp: u64,
    id: u32,
    msg_flags: u16,
    dlc: u16,
    res1: u64,
    data: [u8; 8],
    res2: u64,
}
const _: () = assert!(size_of::<Event>() == 48);

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    fn WaitForSingleObject(handle: *mut c_void, timeout_ms: u32) -> u32;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegGetValueW(
        key: isize,
        sub_key: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut u16,
        size: *mut u32,
    ) -> i32;
}

/// The functions of the library that are used here.
struct Api {
    open_driver: unsafe extern "system" fn() -> Status,
    channel_mask: unsafe extern "system" fn(c_int, c_int, c_int) -> u64,
    open_port: unsafe extern "system" fn(
        *mut c_long,
        *const c_char,
        u64,
        *mut u64,
        c_uint,
        c_uint,
        c_uint,
    ) -> Status,
    set_notification: unsafe extern "system" fn(c_long, *mut *mut c_void, c_int) -> Status,
    activate: unsafe extern "system" fn(c_long, u64, c_uint, c_uint) -> Status,
    deactivate: unsafe extern "system" fn(c_long, u64) -> Status,
    close_port: unsafe extern "system" fn(c_long) -> Status,
    receive: unsafe extern "system" fn(c_long, *mut c_uint, *mut Event) -> Status,
    transmit: unsafe extern "system" fn(c_long, u64, *mut c_uint, *mut Event) -> Status,
    error_string: unsafe extern "system" fn(Status) -> *const c_char,
}

impl Api {
    /// The library with its driver open, for the life of the program.
    fn get() -> io::Result<&'static Self> {
        static API: OnceLock<Result<Api, String>> = OnceLock::new();
        API.get_or_init(Self::load)
            .as_ref()
            .map_err(|e| io::Error::new(ErrorKind::NotFound, e.clone()))
    }

    // The fields of Self give the types.
    #[allow(clippy::missing_transmute_annotations)]
    fn load() -> Result<Self, String> {
        let module = load_library().ok_or(format!(
            "{LIBRARY} not found; it comes with CANape, or put it beside this program"
        ))?;
        macro_rules! function {
            ($name:literal) => {{
                // SAFETY: a loaded module and a terminated name.
                let address = unsafe { GetProcAddress(module, $name.as_ptr()) };
                if address.is_null() {
                    return Err(format!("{LIBRARY} has no {}", $name.to_string_lossy()));
                }
                // SAFETY: the field has the type of this function in vxlapi.h.
                unsafe { std::mem::transmute(address) }
            }};
        }
        let api = Self {
            open_driver: function!(c"xlOpenDriver"),
            channel_mask: function!(c"xlGetChannelMask"),
            open_port: function!(c"xlOpenPort"),
            set_notification: function!(c"xlSetNotification"),
            activate: function!(c"xlActivateChannel"),
            deactivate: function!(c"xlDeactivateChannel"),
            close_port: function!(c"xlClosePort"),
            receive: function!(c"xlReceive"),
            transmit: function!(c"xlCanTransmit"),
            error_string: function!(c"xlGetErrorString"),
        };
        // SAFETY: no arguments.
        let status = unsafe { (api.open_driver)() };
        api.check(status, "xlOpenDriver")
            .map_err(|e| e.to_string())?;
        Ok(api)
    }

    fn check(&self, status: Status, call: &str) -> io::Result<()> {
        if status == SUCCESS {
            return Ok(());
        }
        // SAFETY: the library returns a static text for every status.
        let text = unsafe {
            let text = (self.error_string)(status);
            if text.is_null() {
                "unknown error".into()
            } else {
                CStr::from_ptr(text).to_string_lossy()
            }
        };
        Err(io::Error::other(format!("{call}: {text} ({status})")))
    }
}

const LIBRARY: &str = if cfg!(target_pointer_width = "64") {
    "vxlapi64.dll"
} else {
    "vxlapi.dll"
};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn load_library() -> Option<*mut c_void> {
    const APPLICATION_DIR: u32 = 0x200;
    const SYSTEM32: u32 = 0x800;
    const DLL_LOAD_DIR: u32 = 0x100;
    let load = |path: &str, flags| {
        // SAFETY: a terminated path.
        let module = unsafe { LoadLibraryExW(wide(path).as_ptr(), std::ptr::null_mut(), flags) };
        (!module.is_null()).then_some(module)
    };
    load(LIBRARY, APPLICATION_DIR | SYSTEM32).or_else(|| {
        let path = format!("{}\\Exec64\\{LIBRARY}", canape_folder()?);
        load(&path, DLL_LOAD_DIR | SYSTEM32)
    })
}

/// Where the newest CANape is installed.
fn canape_folder() -> Option<String> {
    const LOCAL_MACHINE: isize = 0x8000_0002_u32 as i32 as isize;
    const REG_SZ: u32 = 2;
    let mut text = [0u16; 512];
    let mut size = size_of_val(&text) as u32;
    // SAFETY: terminated names, and a buffer with its size in bytes.
    let status = unsafe {
        RegGetValueW(
            LOCAL_MACHINE,
            wide("SOFTWARE\\VECTOR\\CANape").as_ptr(),
            wide("Path").as_ptr(),
            REG_SZ,
            std::ptr::null_mut(),
            text.as_mut_ptr(),
            &mut size,
        )
    };
    let end = text.iter().position(|c| *c == 0)?;
    let folder = String::from_utf16_lossy(&text[..end]);
    (status == 0 && end > 0).then(|| folder.trim_end_matches('\\').to_string())
}

/// The number in `vector1`, `vector2`: a channel of Vector's virtual CAN
/// bus. The driver may connect both to one bus, so that a frame sent on one
/// arrives on the other as well. `None` for the name of another interface.
pub fn channel(interface: &str) -> Option<u8> {
    let name = interface.trim().to_ascii_lowercase();
    name.strip_prefix("vector")?.parse().ok().filter(|n| *n > 0)
}

/// An open virtual channel.
pub struct Connection {
    api: &'static Api,
    port: c_long,
    mask: u64,
    /// Signalled when a frame arrives. The driver owns it.
    received: isize,
}

impl Connection {
    /// Opens virtual channel `channel`, counted from 1 as in Vector's
    /// configuration. Other programs may use the channel at the same time;
    /// its bit rate is left to them, and has no effect on a virtual bus.
    pub fn open(channel: u8) -> io::Result<Self> {
        Self::activate(channel).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("Vector virtual CAN channel {channel}: {e}"),
            )
        })
    }

    fn activate(channel: u8) -> io::Result<Self> {
        let api = Api::get()?;
        // SAFETY: calls as documented for the library, on values that live
        // through them.
        unsafe {
            let mask = (api.channel_mask)(HWTYPE_VIRTUAL, 0, c_int::from(channel) - 1);
            if mask == 0 {
                return Err(io::Error::new(
                    ErrorKind::NotFound,
                    "the Vector driver has no such channel",
                ));
            }
            let mut connection = Self {
                api,
                port: INVALID_PORT,
                mask,
                received: 0,
            };
            // No init access: CANape can then have it.
            let mut permission = 0;
            let status = (api.open_port)(
                &mut connection.port,
                c"xcp-server".as_ptr(),
                mask,
                &mut permission,
                RX_QUEUE,
                INTERFACE_VERSION,
                BUS_TYPE_CAN,
            );
            api.check(status, "xlOpenPort")?;
            let mut handle = std::ptr::null_mut();
            let status = (api.set_notification)(connection.port, &mut handle, 1);
            api.check(status, "xlSetNotification")?;
            connection.received = handle as isize;
            let status = (api.activate)(connection.port, mask, BUS_TYPE_CAN, 0);
            api.check(status, "xlActivateChannel")?;
            Ok(connection)
        }
    }

    /// Sends a frame of up to 8 bytes.
    pub fn send(&mut self, id: u32, extended: bool, data: &[u8]) -> io::Result<()> {
        let len = data.len().min(8);
        let mut event = Event {
            tag: TRANSMIT_MSG,
            id: if extended { id | EXTENDED } else { id },
            dlc: len as u16,
            ..Event::default()
        };
        event.data[..len].copy_from_slice(&data[..len]);
        let mut count: c_uint = 1;
        // SAFETY: an open port and one event.
        let status = unsafe { (self.api.transmit)(self.port, self.mask, &mut count, &mut event) };
        self.api.check(status, "xlCanTransmit")
    }

    /// Waits up to `timeout` for a data frame of another program.
    pub fn recv(&mut self, timeout: Duration) -> io::Result<Option<Frame>> {
        let deadline = Instant::now() + timeout;
        loop {
            let mut event = Event::default();
            let mut count: c_uint = 1;
            // SAFETY: an open port and room for one event.
            let status = unsafe { (self.api.receive)(self.port, &mut count, &mut event) };
            if status != QUEUE_IS_EMPTY {
                self.api.check(status, "xlReceive")?;
                if count > 0 && event.tag == RECEIVE_MSG && event.msg_flags & NOT_DATA == 0 {
                    let len = usize::from(event.dlc).min(8);
                    return Ok(Some(Frame {
                        id: event.id & !EXTENDED,
                        extended: event.id & EXTENDED != 0,
                        data: event.data[..len].to_vec(),
                    }));
                }
                continue;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            let ms = left.as_micros().div_ceil(1000).min(1_000_000) as u32;
            // SAFETY: the port's event handle.
            unsafe { WaitForSingleObject(self.received as *mut c_void, ms) };
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        if self.port != INVALID_PORT {
            // SAFETY: the port is open and not used again.
            unsafe {
                (self.api.deactivate)(self.port, self.mask);
                (self.api.close_port)(self.port);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(channel("vector1"), Some(1));
        assert_eq!(channel(" Vector2 "), Some(2));
        for other in ["vector", "vector0", "vectorx", "vcan0", "vector1@host"] {
            assert_eq!(channel(other), None, "{other}");
        }
    }
}

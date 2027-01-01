//! The interfaces and files of this computer.

use std::time::Duration;

use xcp_proto::SocketCan;
use xcp_proto::mock::{MockConfig, MockSlave, MockTransport};
use xcp_proto::transport::{CanTransport, Framing, SerialTransport, TcpTransport, Transport};

use crate::session::{ConnectOpts, Session};

pub fn open_transport(
    kind: &str,
    target: &str,
    opts: &ConnectOpts,
) -> Result<Box<dyn Transport>, String> {
    match kind {
        "TCP" => TcpTransport::connect(target, Duration::from_secs(2))
            .map(|t| Box::new(t) as Box<dyn Transport>)
            .map_err(|e| e.to_string()),
        "Serial" => SerialTransport::open(target, 115200, Framing::SXI_LEN_CTR_WORD)
            .map(|t| Box::new(t) as Box<dyn Transport>)
            .map_err(|e| e.to_string()),
        "SocketCAN" => {
            let driver = SocketCan::open(target).map_err(|e| e.to_string())?;
            let t = CanTransport {
                driver,
                tx_id: opts.cto_id,
                rx_id: opts.dto_id,
                extended: opts.extended,
                pad: true,
            };
            Ok(Box::new(t))
        }
        _ => Ok(Box::new(MockTransport::of(MockSlave::flashable(
            MockConfig::default(),
        )))),
    }
}

/// Default target text for a transport with no enumerable devices.
pub fn default_target(kind: &str) -> &'static str {
    match kind {
        "TCP" | "Simulator" => "127.0.0.1:5555",
        "Serial" if cfg!(windows) => "COM3",
        "Serial" => "/dev/ttyUSB0",
        // On Windows can0 of vcan-rs is a real bus; start on the virtual one.
        "SocketCAN" if cfg!(windows) => "vcan0",
        "SocketCAN" => "can0",
        _ => "",
    }
}

/// Devices present on this host for the selected transport, sorted by name.
/// SocketCAN lists every CAN-type netdev (ARPHRD_CAN = 280), vcan included;
/// Windows has no such list, so the name is typed there. Serial lists USB, ACM
/// and on-board UART tty nodes, or the COM ports.
pub fn list_devices(kind: &str) -> Vec<String> {
    let mut out: Vec<String> = match kind {
        "SocketCAN" => std::fs::read_dir("/sys/class/net")
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| {
                std::fs::read_to_string(e.path().join("type")).is_ok_and(|t| t.trim() == "280")
            })
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect(),
        #[cfg(windows)]
        "Serial" => xcp_proto::transport::list_serial_ports(),
        #[cfg(not(windows))]
        "Serial" => std::fs::read_dir("/dev")
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| {
                ["ttyUSB", "ttyACM", "ttyAMA", "ttyTHS", "rfcomm"]
                    .iter()
                    .any(|p| n.starts_with(p))
            })
            .map(|n| format!("/dev/{n}"))
            .collect(),
        _ => Vec::new(),
    };
    out.sort();
    out
}

/// Load an A2L, MAP or SYM file into the shared module and log the result.
pub fn load_module(app: &mut Session, path: &std::path::Path) {
    let path_s = path.display().to_string();
    let loaded = if path_s.ends_with(".map") || path_s.ends_with(".sym") {
        xcp_a2l::load_paths(
            path_s.ends_with(".map").then_some(path),
            None,
            path_s.ends_with(".sym").then_some(path),
            None,
        )
    } else {
        xcp_a2l::load_paths(None, None, None, Some(path))
    };
    match loaded {
        Ok(module) => app.set_module(path.to_path_buf(), module),
        Err(e) => app.shared.lock().unwrap().log(format!("A2L: {e}")),
    }
}

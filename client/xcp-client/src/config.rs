//! Session file for xcp-client: `xcp-client --config session.toml`.
//!
//! Every section and key is optional. A file can say only what it needs:
//!
//! ```toml
//! headless = true            # no window; log to stdout and exit when done
//!
//! [connection]
//! transport = "tcp"          # simulator | tcp | serial | socketcan
//! target    = "127.0.0.1:5555"   # host:port, serial port, or CAN interface (can0, vcan0)
//! cto_id    = 0x7E0          # CAN only: master -> slave id (integer or "0x7E0")
//! dto_id    = 0x7E1          # CAN only: slave -> master id
//! extended  = false          # CAN only: 29-bit identifiers
//! mode      = 0              # CONNECT mode byte
//! a2l       = "demo.a2l"     # A2L, MAP or SYM; relative to this file
//! connect   = true           # connect at startup
//!
//! [measure]
//! signals      = ["*"]       # measurement names; "*" = all
//! calibrations = true        # also sample every characteristic via DAQ
//! start        = true        # start DAQ once connected
//!
//! [record]
//! file = "{date}_{time}_run.mf4"   # set => record DAQ to MDF 4
//!
//! [[write]]                  # calibration writes after connecting
//! name  = "demo_gain"
//! value = 2.5
//!
//! [[read]]                   # headless reads after connecting
//! name  = "demo_counter"     # A2L measurement name, or:
//! # address = "0x1000"
//! # size    = 4
//!
//! [flash]                    # program the flash of the server, and nothing else
//! file    = "firmware.hex"   # Intel HEX, S-record, ELF or .bin; relative to this file
//! address = 0x08000000       # .bin only: where it goes
//! verify  = true             # read back and compare
//! reset   = true             # restart the server afterwards
//!
//! [stop]
//! after_s = 60               # stop DAQ, close the file, then exit (headless)
//! ```

use serde::Deserialize;
use std::path::{Path, PathBuf};
use xcp_a2l::{Measurement, Module};

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub headless: bool,
    #[serde(default)]
    pub connection: Connection,
    #[serde(default)]
    pub measure: Measure,
    pub record: Option<Record>,
    #[serde(default)]
    pub write: Vec<Write>,
    #[serde(default)]
    pub read: Vec<Read>,
    pub flash: Option<Flash>,
    #[serde(default)]
    pub stop: Stop,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    pub transport: Option<String>,
    pub target: Option<String>,
    pub a2l: Option<PathBuf>,
    #[serde(default)]
    pub connect: bool,
    pub cto_id: Option<IntOrText>,
    pub dto_id: Option<IntOrText>,
    pub extended: Option<bool>,
    pub mode: Option<IntOrText>,
}

/// A number given as a TOML integer or as text such as "0x7E0".
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum IntOrText {
    Int(i64),
    Text(String),
}

impl IntOrText {
    /// The value as GUI text: integers become 0x-prefixed hex.
    pub fn text(&self) -> String {
        match self {
            IntOrText::Int(v) => format!("0x{v:X}"),
            IntOrText::Text(t) => t.clone(),
        }
    }

    /// Parse an integer or `0x` hex text as a 32-bit address.
    pub fn addr(&self) -> Result<u32, String> {
        match self {
            IntOrText::Int(v) if *v >= 0 && *v <= u32::MAX as i64 => Ok(*v as u32),
            IntOrText::Int(v) => Err(format!("address {v} is out of range")),
            IntOrText::Text(t) => {
                let s = t.trim();
                if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                    u32::from_str_radix(hex, 16).map_err(|e| format!("address {t}: {e}"))
                } else {
                    s.parse::<u32>().map_err(|e| format!("address {t}: {e}"))
                }
            }
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Measure {
    pub signals: Vec<String>,
    pub calibrations: bool,
    pub start: bool,
}

impl Default for Measure {
    fn default() -> Self {
        Measure {
            signals: vec!["*".into()],
            calibrations: false,
            start: false,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub file: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Write {
    pub name: String,
    pub value: f64,
}

/// One `[[read]]`: an A2L measurement name, or an address and size.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Read {
    pub name: Option<String>,
    pub address: Option<IntOrText>,
    pub size: Option<usize>,
}

/// What to flash. Without a window it is done at once; with one, the Flash
/// tab is filled in and the user starts it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flash {
    pub file: PathBuf,
    pub address: Option<IntOrText>,
    #[serde(default = "yes")]
    pub verify: bool,
    #[serde(default = "yes")]
    pub reset: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stop {
    pub after_s: Option<f64>,
}

impl Config {
    /// Read and check a session file. Relative paths resolve against its folder.
    pub fn load(path: &Path) -> Result<Config, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut cfg: Config =
            toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let dir = path.parent().unwrap_or(Path::new("."));
        if let Some(a2l) = cfg.connection.a2l.as_mut()
            && a2l.is_relative()
        {
            *a2l = dir.join(&*a2l);
        }
        if let Some(r) = cfg.record.as_mut()
            && Path::new(&r.file).is_relative()
        {
            r.file = dir.join(&r.file).display().to_string();
        }
        if let Some(f) = cfg.flash.as_mut()
            && f.file.is_relative()
        {
            f.file = dir.join(&f.file);
        }
        if let Some(kind) = cfg.connection.transport.as_deref() {
            transport_kind(kind)?;
        }
        if cfg.headless && !cfg.connection.connect {
            return Err("headless = true needs [connection] connect = true".into());
        }
        for r in &cfg.read {
            if r.name.is_none() && r.address.is_none() {
                return Err("[[read]] needs name or address".into());
            }
        }
        Ok(cfg)
    }

    /// A run without a window that flashes does nothing else, as the server
    /// restarts: anything more in the file is a mistake.
    pub fn check_flash_only(&self) -> Result<(), String> {
        let more = self.measure.start
            || self.record.is_some()
            || !self.write.is_empty()
            || !self.read.is_empty();
        if self.flash.is_some() && more {
            return Err(
                "[flash] without a window cannot be combined with measuring, recording, \
                 [[write]] or [[read]]"
                    .into(),
            );
        }
        Ok(())
    }

    /// The GUI transport name for `[connection] transport`.
    pub fn kind(&self) -> Option<&'static str> {
        self.connection
            .transport
            .as_deref()
            .and_then(|k| transport_kind(k).ok())
    }
}

pub fn transport_kind(name: &str) -> Result<&'static str, String> {
    match name.to_ascii_lowercase().as_str() {
        "simulator" | "sim" => Ok("Simulator"),
        "tcp" => Ok("TCP"),
        "serial" => Ok("Serial"),
        "socketcan" | "can" => Ok("SocketCAN"),
        other => Err(format!(
            "unknown transport {other:?}: use simulator, tcp, serial or socketcan"
        )),
    }
}

/// Append each characteristic as a measurement so DAQ samples it too.
pub fn add_calibrations(module: &mut Module) {
    let extra: Vec<Measurement> = module
        .characteristics
        .iter()
        .filter(|c| !module.measurements.iter().any(|m| m.name == c.name))
        .map(|c| Measurement {
            name: c.name.clone(),
            description: c.description.clone(),
            datatype: c.datatype.clone(),
            compu: c.compu.clone(),
            address: c.address,
            length: xcp_a2l::datatype_size(&c.datatype),
            lower: c.lower,
            upper: c.upper,
            ..Default::default()
        })
        .collect();
    module.measurements.extend(extra);
}

/// Indices of the measurements named by `[measure] signals`, in module order.
pub fn select(module: &Module, names: &[String]) -> Result<Vec<usize>, String> {
    if names.iter().any(|n| n == "*") {
        return Ok((0..module.measurements.len()).collect());
    }
    if let Some(missing) = names
        .iter()
        .find(|n| !module.measurements.iter().any(|m| &m.name == *n))
    {
        return Err(format!("signal {missing:?} is not in the A2L"));
    }
    Ok(module
        .measurements
        .iter()
        .enumerate()
        .filter(|(_, m)| names.contains(&m.name))
        .map(|(i, _)| i)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn can_ids_take_integers_or_text() {
        let cfg: Config = toml::from_str(
            "[connection]\ntransport = \"socketcan\"\ntarget = \"can1\"\ncto_id = 0x600\ndto_id = \"0x601\"\nextended = true\n",
        )
        .unwrap();
        assert_eq!(cfg.kind(), Some("SocketCAN"));
        assert_eq!(cfg.connection.cto_id.unwrap().text(), "0x600");
        assert_eq!(cfg.connection.dto_id.unwrap().text(), "0x601");
        assert_eq!(cfg.connection.extended, Some(true));
    }

    #[test]
    fn empty_file_is_gui_defaults() {
        let c: Config = toml::from_str("").unwrap();
        assert!(!c.headless && !c.connection.connect && c.record.is_none());
        assert_eq!(c.measure.signals, ["*"]);
    }

    #[test]
    fn full_file_parses() {
        let c: Config = toml::from_str(
            r#"
            headless = true
            [connection]
            transport = "TCP"
            target = "10.0.0.2:5555"
            connect = true
            [measure]
            signals = ["a", "b"]
            calibrations = true
            start = true
            [record]
            file = "x.mf4"
            [[write]]
            name = "gain"
            value = 2
            [[read]]
            name = "demo_counter"
            [[read]]
            address = "0x1000"
            size = 4
            [stop]
            after_s = 60
            "#,
        )
        .unwrap();
        assert_eq!(c.kind(), Some("TCP"));
        assert_eq!(c.write[0].value, 2.0);
        assert_eq!(c.read.len(), 2);
        assert_eq!(c.read[0].name.as_deref(), Some("demo_counter"));
        assert_eq!(c.stop.after_s, Some(60.0));
    }

    #[test]
    fn flash_section() {
        let c: Config = toml::from_str("[flash]\nfile = \"a.bin\"\naddress = 0x100\n").unwrap();
        c.check_flash_only().unwrap();
        let f = c.flash.unwrap();
        assert!(f.verify && f.reset);
        assert_eq!(f.address.unwrap().addr(), Ok(0x100));
        let c: Config =
            toml::from_str("[measure]\nstart = true\n[flash]\nfile = \"a.hex\"\n").unwrap();
        assert!(c.check_flash_only().is_err());
    }

    #[test]
    fn typo_is_rejected() {
        assert!(toml::from_str::<Config>("[conection]\nconnect = true").is_err());
    }
}

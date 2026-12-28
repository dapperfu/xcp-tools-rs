//! Python bindings to the XCP master of xcp-tooling.
//!
//! * [`Client`] wraps `xcp_proto::XcpMaster` over TCP, UDP, SocketCAN or a
//!   serial line, with the memory commands and a DAQ measurement.
//! * [`A2l`] wraps `xcp_a2l::Module`: the measurements, characteristics,
//!   events and compu methods of an A2L file, as Python dicts.
//!
//! The pure Python package `xcp_tools` builds the friendly layer (read and
//! write by name, value decoding) on top of this module, `xcp_tools._native`.

use std::sync::Mutex;
use std::time::Duration;

use pyo3::create_exception;
use pyo3::exceptions::{PyException, PyKeyError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList};

use xcp_a2l::Module;
use xcp_proto::transport::{CanTransport, Framing, SerialTransport, TcpTransport, Transport};
use xcp_proto::{
    DaqDecoder, DaqEventInfo, DaqPlan, DaqSample, DaqSignal, SocketCan, UdpTransport, XcpError,
    XcpMaster,
};

create_exception!(_native, XcpException, PyException, "An XCP command failed.");
create_exception!(
    _native,
    XcpTimeout,
    XcpException,
    "The server did not answer a command in time."
);
create_exception!(
    _native,
    XcpServerError,
    XcpException,
    "The server answered a command with an ERR packet."
);

fn to_py(e: XcpError) -> PyErr {
    match &e {
        XcpError::Timeout { .. } => XcpTimeout::new_err(e.to_string()),
        XcpError::Slave { command, code } => {
            XcpServerError::new_err((e.to_string(), *command, *code))
        }
        _ => XcpException::new_err(e.to_string()),
    }
}

fn io_err(e: std::io::Error) -> PyErr {
    XcpException::new_err(format!("transport error: {e}"))
}

/// An active DAQ measurement: the decoder and the order of the signals.
struct Daq {
    decoder: DaqDecoder,
}

struct Inner {
    master: XcpMaster,
    daq: Option<Daq>,
}

/// A connection to an XCP server.
///
/// Make one with a transport constructor (`Client.tcp`, `Client.udp`,
/// `Client.socketcan`, `Client.serial`), then call `connect()`. Every
/// command releases the GIL while it waits for the server.
#[pyclass(module = "xcp_tools._native")]
pub struct Client {
    inner: Mutex<Inner>,
}

impl Client {
    fn from_transport(t: Box<dyn Transport>, timeout_s: f64) -> Self {
        let mut master = XcpMaster::new(t);
        master.timeout = Duration::from_secs_f64(timeout_s);
        Client {
            inner: Mutex::new(Inner { master, daq: None }),
        }
    }

    /// Run `f` on the master without the GIL.
    fn with<T: Send>(
        &self,
        py: Python<'_>,
        f: impl FnOnce(&mut Inner) -> Result<T, XcpError> + Send,
    ) -> PyResult<T> {
        py.detach(|| {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            f(&mut g)
        })
        .map_err(to_py)
    }
}

fn event_dict<'py>(py: Python<'py>, e: &DaqEventInfo) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("channel", e.channel)?;
    d.set_item("name", &e.name)?;
    d.set_item("properties", e.properties)?;
    d.set_item("max_daq_list", e.max_daq_list)?;
    d.set_item("time_cycle", e.time_cycle)?;
    d.set_item("time_unit", e.time_unit)?;
    d.set_item("priority", e.priority)?;
    d.set_item("cycle_seconds", e.cycle_seconds())?;
    Ok(d)
}

#[pymethods]
impl Client {
    /// XCP on TCP, `addr` like "127.0.0.1:5555".
    #[staticmethod]
    #[pyo3(signature = (addr, timeout = 1.0))]
    fn tcp(py: Python<'_>, addr: String, timeout: f64) -> PyResult<Self> {
        let t = py
            .detach(|| TcpTransport::connect(&addr, Duration::from_secs_f64(timeout)))
            .map_err(io_err)?;
        Ok(Self::from_transport(Box::new(t), timeout))
    }

    /// XCP on UDP, `addr` like "127.0.0.1:5555".
    #[staticmethod]
    #[pyo3(signature = (addr, timeout = 1.0))]
    fn udp(addr: String, timeout: f64) -> PyResult<Self> {
        let t = UdpTransport::connect(&addr).map_err(io_err)?;
        Ok(Self::from_transport(Box::new(t), timeout))
    }

    /// XCP on CAN: "vcan0" is a SocketCAN interface on Linux and one of
    /// vcan-rs on Windows, "vcan0@host:port" one of a socketcand server.
    ///
    /// `tx_id` carries the commands (master to server), `rx_id` the
    /// responses and DAQ packets. `pad` fills every frame to 8 bytes.
    #[staticmethod]
    #[pyo3(signature = (interface, tx_id = 0x7E0, rx_id = 0x7E1, extended = false, pad = true, timeout = 1.0))]
    fn socketcan(
        interface: String,
        tx_id: u32,
        rx_id: u32,
        extended: bool,
        pad: bool,
        timeout: f64,
    ) -> PyResult<Self> {
        let driver = SocketCan::open(&interface).map_err(io_err)?;
        let t = CanTransport {
            driver,
            tx_id,
            rx_id,
            extended,
            pad,
        };
        Ok(Self::from_transport(Box::new(t), timeout))
    }

    /// XCP on a serial line (SxI, LEN and CTR words, no checksum).
    #[staticmethod]
    #[pyo3(signature = (port, baud = 115200, timeout = 1.0))]
    fn serial(port: String, baud: u32, timeout: f64) -> PyResult<Self> {
        let t = SerialTransport::open(&port, baud, Framing::SXI_LEN_CTR_WORD).map_err(io_err)?;
        Ok(Self::from_transport(Box::new(t), timeout))
    }

    /// The transport, as a URL-like string.
    #[getter]
    fn transport(&self) -> String {
        self.inner.lock().unwrap().master.transport_name()
    }

    /// Command timeout in seconds.
    #[getter]
    fn get_timeout(&self) -> f64 {
        self.inner.lock().unwrap().master.timeout.as_secs_f64()
    }
    #[setter]
    fn set_timeout(&self, value: f64) -> PyResult<()> {
        if !(value > 0.0) {
            return Err(PyValueError::new_err("timeout must be > 0"));
        }
        self.inner.lock().unwrap().master.timeout = Duration::from_secs_f64(value);
        Ok(())
    }

    #[getter]
    fn connected(&self) -> bool {
        self.inner.lock().unwrap().master.is_connected()
    }

    /// CONNECT; returns what the server reported.
    fn connect<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let i = self.with(py, |g| g.master.connect())?;
        let d = PyDict::new(py);
        d.set_item("resource", i.resource)?;
        d.set_item("comm_mode_basic", i.comm_mode_basic)?;
        d.set_item("big_endian", i.big_endian)?;
        d.set_item("address_granularity", i.address_granularity)?;
        d.set_item("max_cto", i.max_cto)?;
        d.set_item("max_dto", i.max_dto)?;
        d.set_item("protocol_version", i.protocol_version)?;
        d.set_item("transport_version", i.transport_version)?;
        d.set_item("supports_daq", i.supports_daq())?;
        d.set_item("supports_cal", i.supports_cal())?;
        Ok(d)
    }

    /// Byte order of the server, known after `connect()`.
    #[getter]
    fn big_endian(&self) -> bool {
        self.inner.lock().unwrap().master.info.big_endian
    }

    /// DISCONNECT (stops a running DAQ measurement first).
    fn disconnect(&self, py: Python<'_>) -> PyResult<()> {
        self.with(py, |g| {
            if g.daq.take().is_some() {
                let _ = DaqPlan::stop(&mut g.master);
            }
            g.master.disconnect()
        })
    }

    /// GET_STATUS: (session status, resource protection, session id).
    fn get_status(&self, py: Python<'_>) -> PyResult<(u8, u8, u16)> {
        self.with(py, |g| g.master.get_status())
    }

    /// SYNCH.
    fn synch(&self, py: Python<'_>) -> PyResult<()> {
        self.with(py, |g| g.master.synch())
    }

    /// GET_ID of `id_type` (1 = ASAM-MC2 file name).
    #[pyo3(signature = (id_type = 1))]
    fn get_id(&self, py: Python<'_>, id_type: u8) -> PyResult<String> {
        self.with(py, |g| g.master.get_id(id_type))
    }

    /// Read `length` bytes at `address` (SET_MTA + UPLOAD, or SHORT_UPLOAD).
    #[pyo3(signature = (address, length, ext = 0))]
    fn read_memory<'py>(
        &self,
        py: Python<'py>,
        address: u32,
        length: usize,
        ext: u8,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let v = self.with(py, |g| g.master.read_memory(address, ext, length))?;
        Ok(PyBytes::new(py, &v))
    }

    /// Write `data` at `address` (SET_MTA + DOWNLOAD).
    #[pyo3(signature = (address, data, ext = 0))]
    fn write_memory(&self, py: Python<'_>, address: u32, data: Vec<u8>, ext: u8) -> PyResult<()> {
        self.with(py, |g| g.master.write_memory(address, ext, &data))
    }

    /// Send a raw command packet, returns the positive response (with PID).
    fn command<'py>(&self, py: Python<'py>, packet: Vec<u8>) -> PyResult<Bound<'py, PyBytes>> {
        let v = self.with(py, |g| g.master.command(&packet))?;
        Ok(PyBytes::new(py, &v))
    }

    /// GET_DAQ_PROCESSOR_INFO and GET_DAQ_RESOLUTION_INFO.
    fn daq_info<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let i = self.with(py, |g| g.master.get_daq_info())?;
        let d = PyDict::new(py);
        d.set_item("properties", i.properties)?;
        d.set_item("dynamic", i.dynamic())?;
        d.set_item("max_daq", i.max_daq)?;
        d.set_item("max_event_channel", i.max_event_channel)?;
        d.set_item("min_daq", i.min_daq)?;
        d.set_item("max_odt_entry_size", i.max_odt_entry_size)?;
        d.set_item("timestamp_supported", i.timestamp_supported())?;
        d.set_item("timestamp_size", i.timestamp_size())?;
        d.set_item("timestamp_resolution", i.timestamp_resolution())?;
        d.set_item("id_field_size", i.id_field_size())?;
        Ok(d)
    }

    /// The event channels of the server (GET_DAQ_EVENT_INFO for each).
    fn daq_events<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let evs = self.with(py, |g| {
            let info = g.master.get_daq_info()?;
            Ok(g.master.get_daq_events(&info))
        })?;
        let l = PyList::empty(py);
        for e in &evs {
            l.append(event_dict(py, e)?)?;
        }
        Ok(l)
    }

    /// Configure dynamic DAQ lists and start them.
    ///
    /// `signals` is a list of `(address, size, event, prescaler)` or
    /// `(address, size, event, prescaler, ext)`; samples come back with the
    /// index of the signal in this list.
    fn start_daq(&self, py: Python<'_>, signals: Vec<Bound<'_, PyAny>>) -> PyResult<()> {
        let mut sigs = Vec::with_capacity(signals.len());
        for (i, s) in signals.iter().enumerate() {
            let (addr, size, event, prescaler, ext): (u32, usize, u16, u8, u8) =
                match s.extract::<(u32, usize, u16, u8, u8)>() {
                    Ok(t) => t,
                    Err(_) => {
                        let (a, z, e, p): (u32, usize, u16, u8) = s.extract()?;
                        (a, z, e, p, 0)
                    }
                };
            sigs.push(DaqSignal {
                id: i,
                addr,
                ext,
                size,
                event,
                prescaler,
            });
        }
        self.with(py, move |g| {
            if g.daq.take().is_some() {
                let _ = DaqPlan::stop(&mut g.master);
            }
            let info = g.master.get_daq_info()?;
            let max_dto = g.master.info.max_dto as usize;
            let be = g.master.info.big_endian;
            let mut plan = DaqPlan::build(&sigs, &info, max_dto, be)?;
            plan.start(&mut g.master)?;
            g.daq = Some(Daq {
                decoder: DaqDecoder::new(plan),
            });
            Ok(())
        })
    }

    /// Wait up to `timeout` seconds for DAQ packets and decode them.
    ///
    /// Returns a list of `(signal index, timestamp or None, bytes)`.
    #[pyo3(signature = (timeout = 0.1))]
    fn poll_daq<'py>(&self, py: Python<'py>, timeout: f64) -> PyResult<Bound<'py, PyList>> {
        let samples: Vec<DaqSample> = self.with(py, |g| {
            let Inner { master, daq } = g;
            let Some(daq) = daq.as_mut() else {
                return Err(XcpError::Unsupported("no DAQ measurement running".into()));
            };
            master.poll(Duration::from_secs_f64(timeout))?;
            let mut out = Vec::new();
            while let Some((_, p)) = master.pop_dto() {
                daq.decoder.decode(&p, &mut out);
            }
            Ok(out)
        })?;
        let l = PyList::empty(py);
        for s in samples {
            l.append((s.id, s.timestamp, PyBytes::new(py, &s.data)))?;
        }
        Ok(l)
    }

    /// DAQ statistics: completed cycles, dropped cycles, unknown packets.
    fn daq_stats(&self) -> (u64, u64, u64) {
        let g = self.inner.lock().unwrap();
        match &g.daq {
            Some(d) => (d.decoder.cycles, d.decoder.dropped_cycles, d.decoder.unknown_packets),
            None => (0, 0, 0),
        }
    }

    /// Stop the DAQ measurement.
    fn stop_daq(&self, py: Python<'_>) -> PyResult<()> {
        self.with(py, |g| {
            if g.daq.take().is_some() {
                DaqPlan::stop(&mut g.master)?;
                let _ = g.master.free_daq();
            }
            Ok(())
        })
    }

    fn __repr__(&self) -> String {
        format!("<xcp_tools.Client {}>", self.transport())
    }
}

// ------------------------------------------------------------------ A2L

/// A parsed A2L file.
#[pyclass(module = "xcp_tools._native")]
pub struct A2l {
    module: Module,
}

fn compu_dict<'py>(py: Python<'py>, m: &Module, name: &str) -> PyResult<Option<Bound<'py, PyDict>>> {
    let Some(c) = m.compu.iter().find(|c| c.name == name) else {
        return Ok(None);
    };
    let d = PyDict::new(py);
    d.set_item("name", &c.name)?;
    d.set_item("unit", &c.unit)?;
    d.set_item("factor", c.factor)?;
    d.set_item("offset", c.offset)?;
    let table = PyDict::new(py);
    if let Some(v) = m.vtabs.iter().find(|v| v.name == c.vtab) {
        for (k, s) in &v.pairs {
            table.set_item(*k, s)?;
        }
    }
    d.set_item("vtab", table)?;
    Ok(Some(d))
}

impl A2l {
    fn event_channel(&self, ev: &str) -> Option<u16> {
        if let Some(n) = ev.strip_prefix('#') {
            return n.parse().ok();
        }
        self.module.events.iter().find(|e| e.name == ev).map(|e| e.channel)
    }

    fn measurement_dict<'py>(
        &self,
        py: Python<'py>,
        m: &xcp_a2l::Measurement,
    ) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("name", &m.name)?;
        d.set_item("kind", "MEASUREMENT")?;
        d.set_item("description", &m.description)?;
        d.set_item("datatype", &m.datatype)?;
        d.set_item("unit", &m.unit)?;
        d.set_item("address", m.address)?;
        d.set_item("length", m.length)?;
        d.set_item("lower", m.lower)?;
        d.set_item("upper", m.upper)?;
        d.set_item("event", &m.event)?;
        d.set_item("event_channel", self.event_channel(&m.event))?;
        d.set_item("dims", m.dims.clone())?;
        d.set_item("bit_mask", m.bit_mask)?;
        d.set_item("compu", compu_dict(py, &self.module, &m.compu)?)?;
        d.set_item("writable", false)?;
        Ok(d)
    }

    fn characteristic_dict<'py>(
        &self,
        py: Python<'py>,
        c: &xcp_a2l::Characteristic,
    ) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("name", &c.name)?;
        d.set_item("kind", "CHARACTERISTIC")?;
        d.set_item("type", &c.kind)?;
        d.set_item("description", &c.description)?;
        d.set_item("datatype", &c.datatype)?;
        d.set_item("address", c.address)?;
        d.set_item("length", c.length)?;
        d.set_item("lower", c.lower)?;
        d.set_item("upper", c.upper)?;
        d.set_item("dims", c.dims.clone())?;
        d.set_item("bit_mask", c.bit_mask)?;
        d.set_item("compu", compu_dict(py, &self.module, &c.compu)?)?;
        d.set_item("writable", true)?;
        Ok(d)
    }
}

#[pymethods]
impl A2l {
    /// Parse A2L text.
    #[new]
    fn new(text: &str) -> PyResult<Self> {
        Module::parse(text)
            .map(|module| A2l { module })
            .map_err(PyValueError::new_err)
    }

    /// Read and parse an A2L file.
    #[staticmethod]
    fn from_file(path: std::path::PathBuf) -> PyResult<Self> {
        let text = std::fs::read_to_string(&path)
            .map_err(|e| PyValueError::new_err(format!("{}: {e}", path.display())))?;
        Self::new(&text)
    }

    #[getter]
    fn name(&self) -> String {
        self.module.name.clone()
    }

    /// BYTE_ORDER of MOD_COMMON (MSB_FIRST = big endian).
    #[getter]
    fn big_endian(&self) -> bool {
        !self.module.little_endian
    }

    /// The DAQ events: list of dicts (name, channel, cycle).
    fn events<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let l = PyList::empty(py);
        for e in &self.module.events {
            let d = PyDict::new(py);
            d.set_item("name", &e.name)?;
            d.set_item("channel", e.channel)?;
            d.set_item("cycle", e.cycle)?;
            l.append(d)?;
        }
        Ok(l)
    }

    fn measurements<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let l = PyList::empty(py);
        for m in &self.module.measurements {
            l.append(self.measurement_dict(py, m)?)?;
        }
        Ok(l)
    }

    fn characteristics<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let l = PyList::empty(py);
        for c in &self.module.characteristics {
            l.append(self.characteristic_dict(py, c)?)?;
        }
        Ok(l)
    }

    /// The MEASUREMENT or CHARACTERISTIC called `name`, as a dict.
    fn get<'py>(&self, py: Python<'py>, name: &str) -> PyResult<Bound<'py, PyDict>> {
        if let Some(m) = self.module.measurement(name) {
            return self.measurement_dict(py, m);
        }
        if let Some(c) = self.module.characteristic(name) {
            return self.characteristic_dict(py, c);
        }
        Err(PyKeyError::new_err(name.to_string()))
    }

    fn __contains__(&self, name: &str) -> bool {
        self.module.measurement(name).is_some() || self.module.characteristic(name).is_some()
    }

    /// Write the module back as A2L text.
    fn to_text(&self) -> String {
        self.module.write()
    }

    fn __repr__(&self) -> String {
        format!(
            "<xcp_tools.A2l {} ({} measurements, {} characteristics)>",
            self.module.name,
            self.module.measurements.len(),
            self.module.characteristics.len()
        )
    }
}

/// Size in bytes of an A2L datatype ("UBYTE", "FLOAT32_IEEE", ...).
#[pyfunction]
fn datatype_size(datatype: &str) -> usize {
    xcp_a2l::datatype_size(datatype)
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Client>()?;
    m.add_class::<A2l>()?;
    m.add_function(wrap_pyfunction!(datatype_size, m)?)?;
    let py = m.py();
    m.add("XcpException", py.get_type::<XcpException>())?;
    m.add("XcpTimeout", py.get_type::<XcpTimeout>())?;
    m.add("XcpServerError", py.get_type::<XcpServerError>())?;
    Ok(())
}

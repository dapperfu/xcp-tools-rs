//! One connection to an XCP server: its settings, what is known of the server,
//! and the worker that talks to it.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::thread;
use std::time::Duration;

use xcp_a2l::{Measurement, Module, datatype_size};
use xcp_proto::daq::{DaqDecoder, DaqPlan, DaqSignal};
use xcp_proto::{Transport, XcpMaster};

use crate::flash::{FlashForm, FlashJob, Flashing};
use crate::record::Recorder;

pub enum Command {
    Connect {
        kind: String,
        target: String,
        module: Box<Module>,
        opts: ConnectOpts,
    },
    Start {
        selected: Vec<usize>,
    },
    Stop,
    Write {
        index: usize,
        text: String,
    },
    Disconnect,
    /// Set (Some) or clear (None) the recording filename pattern.
    Record(Option<String>),
    /// The server is gone, for example after a reset: forget the connection
    /// without a word to it.
    Lost,
    /// GET_STATUS after connect; the log line is what headless prints.
    Status,
    /// UPLOAD one measurement or address from `[[read]]`.
    Read {
        name: Option<String>,
        address: Option<u32>,
        size: Option<usize>,
    },
    /// Program the flash of the server.
    Flash(FlashJob),
}

pub struct Shared {
    pub status: String,
    pub log: Vec<String>,
    pub module: Option<Module>,
    pub samples: HashMap<usize, Vec<[f64; 2]>>,
    pub values: HashMap<usize, f64>,
    pub events: Vec<String>,
    pub daq_lines: Vec<String>,
    pub daq_running: bool,
    /// Transport time that is 0 s on the time axis.
    pub t0: Option<Duration>,
    /// What `t0` is after a connect. None: the time of the first sample.
    pub origin: Option<Duration>,
    /// Seconds of samples kept per measurement; older ones are dropped.
    pub history_s: f64,
    /// File currently being recorded, if any.
    pub recording: Option<String>,
    /// Characteristic values read from the server on connect.
    pub cal_read: Vec<Option<f64>>,
    /// Bumped each time `cal_read` is refreshed.
    pub cal_gen: u64,
    pub flash: Flashing,
}

/// Editable CONNECT settings: the CTO/DTO CAN identifiers and the mode byte.
#[derive(Clone, Copy, Debug)]
pub struct ConnectOpts {
    /// CAN id for CTO commands, master -> slave.
    pub cto_id: u32,
    /// CAN id for responses and DTOs, slave -> master.
    pub dto_id: u32,
    /// 29-bit CAN identifiers.
    pub extended: bool,
    /// CONNECT mode byte: 0 normal, 1 user defined.
    pub mode: u8,
}

/// One server connection: its description file, settings and worker thread.
pub struct Session {
    /// Description file; None means the built-in demo module.
    pub path: Option<std::path::PathBuf>,
    pub shared: Arc<Mutex<Shared>>,
    pub tx: Sender<Command>,
    /// The worker, unless it has a thread of its own.
    worker: Option<Worker>,
    pub kind: String,
    pub target: String,
    pub cto_id: String,
    pub dto_id: String,
    pub extended: bool,
    pub connect_mode: String,
    pub selected: Vec<bool>,
    /// Per measurement: plotted on Left 1, Left 2, Right 1, Right 2.
    pub axes: Vec<[bool; 4]>,
    pub cal_text: HashMap<usize, String>,
    /// `Shared::cal_gen` last copied into `cal_text`.
    pub cal_gen: u64,
    /// The Flash tab.
    pub flash: FlashForm,
}

impl Session {
    /// A session on the interfaces of this computer, with a worker thread.
    #[cfg(feature = "desktop")]
    #[allow(clippy::new_without_default)]
    pub fn new() -> Session {
        Session::threaded(Box::new(crate::host::open_transport))
    }

    /// A session with a worker thread. `open` makes the transport on each
    /// connect, and runs in that thread.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn threaded(open: Opener) -> Session {
        let mut s = Session::in_step(open);
        if let Some(mut worker) = s.worker.take() {
            let pause = Duration::from_millis(20);
            thread::spawn(move || {
                while worker.step(pause) {
                    if !worker.acquiring() {
                        thread::sleep(pause);
                    }
                }
            });
        }
        s
    }

    /// A session without a thread: it works during [`Session::step`]. `open`
    /// makes the transport on each connect.
    pub fn in_step(open: Opener) -> Session {
        let shared = Arc::new(Mutex::new(Shared {
            status: "disconnected".into(),
            log: Vec::new(),
            module: None,
            samples: HashMap::new(),
            values: HashMap::new(),
            events: Vec::new(),
            daq_lines: Vec::new(),
            daq_running: false,
            t0: None,
            origin: None,
            history_s: 60.0,
            recording: None,
            cal_read: Vec::new(),
            cal_gen: 0,
            flash: Flashing::default(),
        }));
        let (tx, rx) = channel();
        let worker = Worker::new(rx, Arc::clone(&shared), open);
        Session {
            path: None,
            shared,
            tx,
            worker: Some(worker),
            kind: "Simulator".into(),
            target: "127.0.0.1:5555".into(),
            cto_id: "0x7E0".into(),
            dto_id: "0x7E1".into(),
            extended: false,
            connect_mode: "0x00".into(),
            selected: Vec::new(),
            axes: Vec::new(),
            cal_text: HashMap::new(),
            cal_gen: 0,
            flash: FlashForm::default(),
        }
    }

    /// Does what was asked for and takes the samples that have arrived. For
    /// a session with a thread there is nothing to do.
    pub fn step(&mut self) {
        if let Some(w) = &mut self.worker {
            w.step(Duration::ZERO);
        }
    }

    /// Whether the connection is made over CAN, with identifiers to set.
    pub fn is_can(&self) -> bool {
        matches!(self.kind.as_str(), "SocketCAN" | "CAN")
    }

    /// Describes the server with `module`, from the file `path`.
    pub fn set_module(&mut self, path: std::path::PathBuf, module: Module) {
        self.selected = vec![false; module.measurements.len()];
        self.axes.clear();
        self.cal_text.clear();
        let mut g = self.shared.lock().unwrap();
        g.log(format!(
            "loaded {} measurements from {}",
            module.measurements.len(),
            path.display()
        ));
        g.cal_read.clear();
        g.values.clear();
        g.samples.clear();
        g.module = Some(module);
        drop(g);
        self.path = Some(path);
    }

    pub fn name(&self) -> String {
        self.path.as_ref().map_or_else(
            || "built-in demo".to_string(),
            |p| {
                p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            },
        )
    }

    /// File name without extension, used to prefix signal names.
    pub fn stem(&self) -> String {
        self.path.as_ref().map_or_else(
            || "demo".to_string(),
            |p| {
                p.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            },
        )
    }

    pub fn connected(&self) -> bool {
        self.shared.lock().unwrap().status.starts_with("connected")
    }

    #[cfg(feature = "desktop")]
    pub fn set_kind(&mut self, kind: &str) {
        self.kind = kind.into();
        self.target = crate::host::list_devices(kind)
            .into_iter()
            .next()
            .unwrap_or_else(|| crate::host::default_target(kind).into());
    }

    pub fn opts(&self) -> Result<ConnectOpts, String> {
        let cto_id = parse_int(&self.cto_id).ok_or(format!("CTO id {:?}", self.cto_id))?;
        let dto_id = parse_int(&self.dto_id).ok_or(format!("DTO id {:?}", self.dto_id))?;
        let mode = parse_int(&self.connect_mode)
            .and_then(|m| u8::try_from(m).ok())
            .ok_or(format!("CONNECT mode {:?}", self.connect_mode))?;
        let max = if self.extended { 0x1FFF_FFFF } else { 0x7FF };
        if cto_id > max || dto_id > max {
            return Err(format!("CAN id above 0x{max:X}"));
        }
        Ok(ConnectOpts {
            cto_id,
            dto_id,
            extended: self.extended,
            mode,
        })
    }
}

/// Parse a decimal or 0x-prefixed hex integer.
pub fn parse_int(text: &str) -> Option<u32> {
    let t = text.trim();
    match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(h) => u32::from_str_radix(h, 16).ok(),
        None => t.parse().ok(),
    }
}

impl Shared {
    pub fn log(&mut self, line: String) {
        self.log.push(line);
        if self.log.len() > 400 {
            self.log.drain(0..100);
        }
    }
}

/// Makes the transport for a connection: transport name, target, settings.
pub type Opener =
    Box<dyn FnMut(&str, &str, &ConnectOpts) -> Result<Box<dyn Transport>, String> + Send>;

/// The side of a session that talks to the server.
struct Worker {
    rx: Receiver<Command>,
    shared: Arc<Mutex<Shared>>,
    open: Opener,
    master: Option<XcpMaster>,
    decoder: Option<DaqDecoder>,
    module: Option<Module>,
    record: Option<String>,
    rec: Recorder,
    running: Vec<usize>,
}

impl Worker {
    fn new(rx: Receiver<Command>, shared: Arc<Mutex<Shared>>, open: Opener) -> Self {
        Self {
            rx,
            shared,
            open,
            master: None,
            decoder: None,
            module: None,
            record: None,
            rec: Recorder::default(),
            running: Vec::new(),
        }
    }

    /// Whether DAQ runs, so that `step` waits for samples.
    #[cfg(not(target_arch = "wasm32"))]
    fn acquiring(&self) -> bool {
        self.master.is_some() && self.decoder.is_some()
    }

    /// Carries out the waiting commands, then takes the samples that arrive
    /// within `wait`. False once the session is gone.
    fn step(&mut self, wait: Duration) -> bool {
        let Worker {
            rx,
            shared,
            open,
            master,
            decoder,
            module,
            record,
            rec,
            running,
        } = self;
        loop {
            let cmd = match rx.try_recv() {
                Ok(cmd) => cmd,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                // The session was removed: its Disconnect has run already.
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    rec.stop(shared);
                    return false;
                }
            };
            match cmd {
                Command::Disconnect => {
                    if let Some(m) = master.as_mut() {
                        let _ = m.disconnect();
                    }
                    *master = None;
                    *decoder = None;
                    rec.stop(shared);
                    shared.lock().unwrap().daq_running = false;
                    shared.lock().unwrap().status = "disconnected".into();
                }
                Command::Lost => {
                    *master = None;
                    *decoder = None;
                    rec.stop(shared);
                    let mut g = shared.lock().unwrap();
                    g.daq_running = false;
                    if g.status != "disconnected" {
                        g.status = "disconnected".into();
                        g.log("connection lost".into());
                    }
                }
                Command::Connect {
                    kind,
                    target,
                    module: loaded,
                    opts,
                } => {
                    *module = Some((*loaded).clone());
                    *decoder = None;
                    match open(&kind, &target, &opts) {
                        Ok(transport) => {
                            let mut m = XcpMaster::new(transport);
                            match m.connect_mode(opts.mode) {
                                Ok(info) => {
                                    let id = m.get_id(0).unwrap_or_default();
                                    let (cal_read, failed) = read_characteristics(&mut m, &loaded);
                                    let events = m
                                        .get_daq_info()
                                        .ok()
                                        .map(|d| m.get_daq_events(&d))
                                        .unwrap_or_default();
                                    let flash = crate::flash::read_info(&mut m);
                                    let mut g = shared.lock().unwrap();
                                    g.flash.info = flash;
                                    g.status = format!(
                                        "connected {kind} CTO {} DTO {} id {id}",
                                        info.max_cto, info.max_dto
                                    );
                                    let status = g.status.clone();
                                    g.log(format!(
                                        "CONNECT resource 0x{:02X} {status}",
                                        info.resource
                                    ));
                                    g.events = events
                                        .iter()
                                        .map(|e| {
                                            format!(
                                                "{} ch {} {}",
                                                e.name,
                                                e.channel,
                                                e.cycle_seconds()
                                                    .map(|s| format!("{s:.4}s"))
                                                    .unwrap_or_default()
                                            )
                                        })
                                        .collect();
                                    let n = cal_read.iter().flatten().count();
                                    if !cal_read.is_empty() {
                                        g.log(format!(
                                            "read {n} of {} characteristic(s) from memory",
                                            cal_read.len()
                                        ));
                                    }
                                    if let Some(e) = failed {
                                        g.log(format!("UPLOAD: {e}"));
                                    }
                                    g.cal_read = cal_read;
                                    g.cal_gen += 1;
                                    g.module = Some(*loaded);
                                    g.daq_running = false;
                                    g.t0 = g.origin;
                                    g.samples.clear();
                                }
                                Err(e) => {
                                    shared.lock().unwrap().log(format!("CONNECT failed: {e}"))
                                }
                            }
                            *master = Some(m);
                        }
                        Err(e) => shared.lock().unwrap().log(format!("transport: {e}")),
                    }
                }
                Command::Status => {
                    let Some(m) = master.as_mut() else { continue };
                    match m.get_status() {
                        Ok((session, protection, id)) => {
                            shared.lock().unwrap().log(format!(
                                "GET_STATUS session 0x{session:02X} protection 0x{protection:02X} id {id}"
                            ));
                        }
                        Err(e) => shared.lock().unwrap().log(format!("GET_STATUS: {e}")),
                    }
                }
                Command::Read {
                    name,
                    address,
                    size,
                } => {
                    let Some(m) = master.as_mut() else { continue };
                    let Some(module) = module.as_ref() else {
                        continue;
                    };
                    match read_one(m, module, name.as_deref(), address, size) {
                        Ok(line) => shared.lock().unwrap().log(line),
                        Err(e) => shared.lock().unwrap().log(format!("read: {e}")),
                    }
                }
                Command::Flash(job) => {
                    if let (Some(m), true) = (master.as_mut(), decoder.is_some()) {
                        let _ = DaqPlan::stop(m);
                        *decoder = None;
                        rec.stop(shared);
                        shared.lock().unwrap().daq_running = false;
                    }
                    if crate::flash::run(master.as_mut(), &job, shared) {
                        *master = None;
                        shared.lock().unwrap().status = "disconnected".into();
                    }
                }
                Command::Start { selected } => {
                    let Some(m) = master.as_mut() else { continue };
                    let Some(module) = module.as_ref() else {
                        continue;
                    };
                    match start_daq(m, module, &selected) {
                        Ok((built, lines)) => {
                            let mut g = shared.lock().unwrap();
                            g.daq_lines = lines;
                            g.daq_running = true;
                            g.log(format!("DAQ started, {} list(s)", built.lists.len()));
                            *decoder = Some(DaqDecoder::new(built));
                            drop(g);
                            *running = selected.clone();
                            if let Some(p) = record.as_deref() {
                                rec.start(p, module, &selected, shared);
                            }
                        }
                        Err(e) => shared.lock().unwrap().log(format!("DAQ: {e}")),
                    }
                }
                Command::Stop => {
                    let Some(m) = master.as_mut() else { continue };
                    let result = DaqPlan::stop(m);
                    *decoder = None;
                    rec.stop(shared);
                    let mut g = shared.lock().unwrap();
                    g.daq_running = false;
                    match result {
                        Ok(()) => g.log("DAQ stopped".into()),
                        Err(e) => g.log(format!("DAQ stop: {e}")),
                    }
                }
                Command::Record(pattern) => {
                    *record = pattern;
                    match (record.as_deref(), decoder.is_some(), module.as_ref()) {
                        (None, _, _) => rec.stop(shared),
                        (Some(p), true, Some(m)) if rec.writer.is_none() => {
                            rec.start(p, m, running, shared);
                        }
                        _ => {}
                    }
                }
                Command::Write { index, text } => {
                    let Some(m) = master.as_mut() else { continue };
                    let Some(module) = module.as_ref() else {
                        continue;
                    };
                    let Some(c) = module.characteristics.get(index) else {
                        continue;
                    };
                    match encode_value(&text, &c.datatype, module.little_endian) {
                        Ok(bytes) => match m.write_memory(c.address as u32, 0, &bytes) {
                            Ok(()) => {
                                // Show what the server has now, not what was asked for.
                                let now = m.read_memory(c.address as u32, 0, bytes.len());
                                let now = now
                                    .ok()
                                    .map(|b| decode_value(&b, &c.datatype, module.little_endian));
                                let mut g = shared.lock().unwrap();
                                g.log(format!("DOWNLOAD {} = {text}", c.name));
                                if let Some(v) = g.cal_read.get_mut(index) {
                                    *v = now;
                                }
                            }
                            Err(e) => shared
                                .lock()
                                .unwrap()
                                .log(format!("DOWNLOAD {}: {e}", c.name)),
                        },
                        Err(e) => shared.lock().unwrap().log(e),
                    }
                }
            }
        }
        if let (Some(m), Some(plan)) = (master.as_mut(), decoder.as_mut())
            && m.poll(wait).is_ok()
        {
            let mut packet = Vec::new();
            let mut samples = Vec::new();
            while let Some((when, pkt)) = m.pop_dto() {
                plan.decode(&pkt, &mut packet);
                samples.extend(packet.drain(..).map(|s| (when, s)));
            }
            if !samples.is_empty() {
                let mut g = shared.lock().unwrap();
                let module = g.module.clone();
                for (when, s) in samples {
                    let t0 = *g.t0.get_or_insert(when);
                    let t = when.saturating_sub(t0).as_secs_f64();
                    let dtype = module
                        .as_ref()
                        .and_then(|mod_| mod_.measurements.get(s.id))
                        .map(|m| m.datatype.clone())
                        .unwrap_or_else(|| "ULONG".into());
                    let le = module.as_ref().map(|m| m.little_endian).unwrap_or(true);
                    let v = decode_value(&s.data, &dtype, le);
                    g.values.insert(s.id, v);
                    rec.write(s.id, t, v, &mut g);
                    let oldest = t - g.history_s;
                    let series = g.samples.entry(s.id).or_default();
                    series.push([t, v]);
                    trim(series, oldest);
                }
            }
        }
        true
    }
}

/// Drops the samples from before `oldest`, in seconds. It waits until they are
/// an eighth of all, as each time moves the rest.
fn trim(series: &mut Vec<[f64; 2]>, oldest: f64) {
    if series.get(series.len() / 8).is_some_and(|p| p[0] < oldest) {
        series.drain(..series.partition_point(|p| p[0] < oldest));
    }
}

/// Read every characteristic's current value from the server. Returns one
/// entry per characteristic (None where the read failed) and the first error.
fn read_characteristics(m: &mut XcpMaster, module: &Module) -> (Vec<Option<f64>>, Option<String>) {
    let mut first_err = None;
    let values = module
        .characteristics
        .iter()
        .map(|c| {
            let size = datatype_size(&c.datatype).max(1);
            match m.read_memory(c.address as u32, 0, size) {
                Ok(bytes) => Some(decode_value(&bytes, &c.datatype, module.little_endian)),
                Err(e) => {
                    first_err.get_or_insert_with(|| format!("{}: {e}", c.name));
                    None
                }
            }
        })
        .collect();
    (values, first_err)
}

/// Purpose: Headless sessions read named measurements or raw addresses after connect.
/// Rationale: Pytest needs GET_STATUS and [[read]] values in the log without a window.
/// Reference: Req: SRS108, plans/20261224_225301_sil-tools-pytest-suite-gaps.md
fn read_one(
    m: &mut XcpMaster,
    module: &Module,
    name: Option<&str>,
    address: Option<u32>,
    size: Option<usize>,
) -> Result<String, String> {
    if let Some(name) = name {
        let meas = module
            .measurements
            .iter()
            .find(|m| m.name == name)
            .ok_or_else(|| format!("measurement {name:?} is not in the A2L"))?;
        let n = size.unwrap_or_else(|| meas.length.max(datatype_size(&meas.datatype)));
        let bytes = m
            .read_memory(meas.address as u32, 0, n)
            .map_err(|e| e.to_string())?;
        let value = decode_value(&bytes, &meas.datatype, module.little_endian);
        return Ok(format!("read {name} = {value}"));
    }
    let addr = address.ok_or("[[read]] needs name or address")?;
    let n = size.unwrap_or(1);
    let bytes = m.read_memory(addr, 0, n).map_err(|e| e.to_string())?;
    Ok(format!(
        "read 0x{addr:X} = {}",
        bytes
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join("")
    ))
}

fn start_daq(
    m: &mut XcpMaster,
    module: &Module,
    selected: &[usize],
) -> Result<(DaqPlan, Vec<String>), String> {
    let info = m.get_daq_info().map_err(|e| e.to_string())?;
    let mut signals = Vec::new();
    for id in selected {
        let meas: &Measurement = module.measurements.get(*id).ok_or("measurement missing")?;
        let event = module
            .events
            .iter()
            .find(|e| e.name == meas.event)
            .map(|e| e.channel)
            .unwrap_or(0);
        signals.push(DaqSignal {
            id: *id,
            addr: meas.address as u32,
            ext: 0,
            size: meas.length.max(datatype_size(&meas.datatype)),
            event,
            prescaler: 1,
        });
    }
    let mut plan = DaqPlan::build(
        &signals,
        &info,
        m.info.max_dto as usize,
        !module.little_endian,
    )
    .map_err(|e| e.to_string())?;
    plan.start(m).map_err(|e| e.to_string())?;
    let lines = plan
        .lists
        .iter()
        .enumerate()
        .map(|(i, l)| {
            format!(
                "list {i} event {} odts {} pid {}",
                l.event,
                l.odts.len(),
                l.first_pid
            )
        })
        .collect();
    Ok((plan, lines))
}

fn encode_value(text: &str, datatype: &str, little: bool) -> Result<Vec<u8>, String> {
    let v: f64 = text
        .trim()
        .parse()
        .map_err(|_| format!("not a number: {text}"))?;
    let mut bytes = match datatype {
        "SBYTE" => vec![v as i8 as u8],
        "UBYTE" => vec![v as u8],
        "SWORD" => (v as i16).to_le_bytes().to_vec(),
        "UWORD" => (v as u16).to_le_bytes().to_vec(),
        "SLONG" => (v as i32).to_le_bytes().to_vec(),
        "ULONG" => (v as u32).to_le_bytes().to_vec(),
        "FLOAT32_IEEE" => (v as f32).to_le_bytes().to_vec(),
        "FLOAT64_IEEE" => v.to_le_bytes().to_vec(),
        _ => vec![v as u8],
    };
    if !little {
        bytes.reverse();
    }
    Ok(bytes)
}

fn decode_value(data: &[u8], datatype: &str, little: bool) -> f64 {
    let mut b = data.to_vec();
    if !little {
        b.reverse();
    }
    match datatype {
        "SBYTE" => *b.first().unwrap_or(&0) as i8 as f64,
        "UBYTE" => *b.first().unwrap_or(&0) as f64,
        "SWORD" => i16::from_le_bytes([*b.first().unwrap_or(&0), *b.get(1).unwrap_or(&0)]) as f64,
        "UWORD" => u16::from_le_bytes([*b.first().unwrap_or(&0), *b.get(1).unwrap_or(&0)]) as f64,
        "SLONG" => i32::from_le_bytes(pad4(&b)) as f64,
        "FLOAT32_IEEE" => f32::from_le_bytes(pad4(&b)) as f64,
        "FLOAT64_IEEE" => f64::from_le_bytes(pad8(&b)),
        _ => u32::from_le_bytes(pad4(&b)) as f64,
    }
}

fn pad4(b: &[u8]) -> [u8; 4] {
    let mut a = [0u8; 4];
    for (i, v) in b.iter().take(4).enumerate() {
        a[i] = *v;
    }
    a
}
fn pad8(b: &[u8]) -> [u8; 8] {
    let mut a = [0u8; 8];
    for (i, v) in b.iter().take(8).enumerate() {
        a[i] = *v;
    }
    a
}

pub fn simulator_module() -> Module {
    xcp_a2l::Module::parse(
        r#"
        /begin MEASUREMENT demo_counter "tick" ULONG NO_COMPU_METHOD 0 0 0 1
          ECU_ADDRESS 0x20000000
        /end MEASUREMENT
        /begin MEASUREMENT demo_sine "sine" FLOAT32_IEEE NO_COMPU_METHOD 0 0 -1 1
          ECU_ADDRESS 0x20000008
        /end MEASUREMENT
        /begin CHARACTERISTIC demo_gain "gain" VALUE 0x20000004 RL_F32 0 NO_COMPU_METHOD -10 10
        /end CHARACTERISTIC
        /begin RECORD_LAYOUT RL_F32 FNC_VALUES 1 FLOAT32_IEEE ROW_DIR DIRECT /end RECORD_LAYOUT
        /begin EVENT "10ms" "10ms" 0 DAQ 0xFF 10 6 0 /end EVENT
        "#,
    )
    .expect("built-in A2L")
}

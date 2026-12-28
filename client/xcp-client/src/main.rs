//! egui XCP master: connect, plot measurements, edit calibrations, watch DAQ.

mod config;
mod mdf;

use eframe::egui;
use egui_dock::{DockArea, DockState, TabViewer};
use egui_plot::{Line, Plot, PlotPoint, PlotPoints, Polygon};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use xcp_a2l::{Characteristic, Measurement, Module, datatype_size};
use xcp_proto::daq::{DaqDecoder, DaqPlan, DaqSignal};
use xcp_proto::mock::{MockConfig, MockTransport};
use xcp_proto::transport::{CanTransport, Framing, SerialTransport, TcpTransport, Transport};
use xcp_proto::{SocketCan, XcpMaster};

enum Command {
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
    /// GET_STATUS after connect; the log line is what headless prints.
    Status,
    /// UPLOAD one measurement or address from `[[read]]`.
    Read {
        name: Option<String>,
        address: Option<u32>,
        size: Option<usize>,
    },
}

struct Shared {
    status: String,
    log: Vec<String>,
    module: Option<Module>,
    samples: HashMap<usize, Vec<[f64; 2]>>,
    values: HashMap<usize, f64>,
    events: Vec<String>,
    daq_lines: Vec<String>,
    daq_running: bool,
    t0: Option<Instant>,
    /// Samples kept per measurement; older ones are dropped.
    max_samples: usize,
    /// File currently being recorded, if any.
    recording: Option<String>,
    /// Characteristic values read from the server on connect.
    cal_read: Vec<Option<f64>>,
    /// Bumped each time `cal_read` is refreshed.
    cal_gen: u64,
}

/// Editable CONNECT settings: the CTO/DTO CAN identifiers and the mode byte.
#[derive(Clone, Copy, Debug)]
struct ConnectOpts {
    /// CAN id for CTO commands, master -> slave.
    cto_id: u32,
    /// CAN id for responses and DTOs, slave -> master.
    dto_id: u32,
    /// 29-bit CAN identifiers.
    extended: bool,
    /// CONNECT mode byte: 0 normal, 1 user defined.
    mode: u8,
}

/// One server connection: its description file, settings and worker thread.
struct Session {
    /// Description file; None means the built-in demo module.
    path: Option<std::path::PathBuf>,
    shared: Arc<Mutex<Shared>>,
    tx: std::sync::mpsc::Sender<Command>,
    kind: String,
    target: String,
    cto_id: String,
    dto_id: String,
    extended: bool,
    connect_mode: String,
    selected: Vec<bool>,
    /// Per measurement: plotted on Left 1, Left 2, Right 1, Right 2.
    axes: Vec<[bool; 4]>,
    cal_text: HashMap<usize, String>,
    /// `Shared::cal_gen` last copied into `cal_text`.
    cal_gen: u64,
}

impl Session {
    fn new() -> Session {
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
            max_samples: 10_000,
            recording: None,
            cal_read: Vec::new(),
            cal_gen: 0,
        }));
        let (tx, rx) = std::sync::mpsc::channel();
        let worker_shared = Arc::clone(&shared);
        thread::spawn(move || worker(rx, worker_shared));
        Session {
            path: None,
            shared,
            tx,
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
        }
    }

    fn name(&self) -> String {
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
    fn stem(&self) -> String {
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

    fn connected(&self) -> bool {
        self.shared.lock().unwrap().status.starts_with("connected")
    }

    fn set_kind(&mut self, kind: &str) {
        self.kind = kind.into();
        self.target = list_devices(kind)
            .into_iter()
            .next()
            .unwrap_or_else(|| default_target(kind).into());
    }

    fn opts(&self) -> Result<ConnectOpts, String> {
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
fn parse_int(text: &str) -> Option<u32> {
    let t = text.trim();
    match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(h) => u32::from_str_radix(h, 16).ok(),
        None => t.parse().ok(),
    }
}

impl Shared {
    fn log(&mut self, line: String) {
        self.log.push(line);
        if self.log.len() > 400 {
            self.log.drain(0..100);
        }
    }
}

struct XcpApp {
    dock: DockState<Tab>,
    /// One connection per description file; never empty.
    sessions: Vec<Session>,
    /// Session shown in the Measure, Calibrate, DAQ and Log tabs.
    active: usize,
    /// Keep the plot's time axis on the newest samples.
    auto_scroll: bool,
    /// Seconds of history shown while auto scrolling.
    window_s: f64,
    /// Record DAQ samples to an MDF4 file.
    record: bool,
    /// Recording filename; {date}, {time}, {datetime} are substituted.
    record_file: String,
    /// Folder recordings are saved in; defaults to the working directory the
    /// client was started from.
    record_dir: String,
    /// `[stop] after_s` deadline: stop DAQ and recording then.
    stop_at: Option<Instant>,
    /// What a left-drag on the Measure plot does.
    zoom: ZoomMode,
    /// Plot coordinate where the current zoom drag began.
    zoom_from: Option<PlotPoint>,
    /// Fit the plot to the data on the next frame.
    reset_plot: bool,
    /// Time span the plot showed last frame; the axes autoscale over it.
    view_x: Option<(f64, f64)>,
}

#[derive(Clone, Copy, PartialEq)]
enum ZoomMode {
    /// Drag pans; the wheel zooms both axes.
    Pan,
    /// Drag a rectangle to zoom both axes.
    Box,
    /// Drag a span to zoom time only; the wheel zooms time only.
    Horizontal,
    /// Drag a span to zoom value only; the wheel zooms value only.
    Vertical,
}

#[derive(Clone, PartialEq)]
enum Tab {
    Connect,
    Measure,
    Table,
    Calibrate,
    Daq,
    Log,
}

impl Tab {
    const ALL: [Tab; 6] = [
        Tab::Connect,
        Tab::Measure,
        Tab::Table,
        Tab::Calibrate,
        Tab::Daq,
        Tab::Log,
    ];

    fn title(&self) -> &'static str {
        match self {
            Tab::Connect => "Connect",
            Tab::Measure => "Measure",
            Tab::Table => "Table",
            Tab::Calibrate => "Calibrate",
            Tab::Daq => "DAQ",
            Tab::Log => "Log",
        }
    }
}

struct Viewer<'a> {
    app: &'a mut XcpApp,
}

impl TabViewer for Viewer<'_> {
    type Tab = Tab;

    fn title(&mut self, tab: &mut Self::Tab) -> egui::WidgetText {
        tab.title().into()
    }

    fn id(&mut self, tab: &mut Self::Tab) -> egui::Id {
        #[allow(deprecated)]
        egui::Id::new(tab.title())
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Self::Tab) {
        match tab {
            Tab::Connect => connect_ui(ui, self.app),
            Tab::Measure => measure_ui(ui, self.app),
            Tab::Table => table_ui(ui, self.app),
            Tab::Calibrate => cal_ui(ui, self.app),
            Tab::Daq => daq_ui(ui, self.app),
            Tab::Log => log_ui(ui, self.app),
        }
    }
}

fn main() -> eframe::Result {
    if std::env::args().skip(1).any(|a| a == "-h" || a == "--help") {
        println!(
            "Usage: xcp-client [options]

Options:
  --a2l <file>      load this A2L at startup (also --a2l=<file>); repeat it
                    to add one server connection per file
  --config <file>   load a session file (TOML); see examples/*.toml
  --headless        run the session without a window (needs --config)
  --stop-on-stdin-close
                    headless: also stop, finishing the recording, when
                    standard input closes (for a parent process)
  --transport <t>   simulator | tcp | serial | socketcan
  --target <t>      host:port, serial port, or CAN interface: can0, vcan0 (SocketCAN
                    on Linux, vcan-rs on Windows), or vcan0@host:port for a
                    socketcand server
  --cto-id <id>     CAN id master -> slave (decimal or 0x hex)
  --dto-id <id>     CAN id slave -> master
  --extended        29-bit CAN identifiers
  --mode <n>        CONNECT mode byte
  --connect         connect at startup
These override the session file's [connection] keys.
  -h, --help        show this help"
        );
        return Ok(());
    }
    let mut cfg = match arg_value("--config").map(|p| config::Config::load(&p)) {
        None => config::Config::default(),
        Some(Ok(c)) => c,
        Some(Err(e)) => {
            eprintln!("xcp-client: {e}");
            std::process::exit(2);
        }
    };
    if let Err(e) = apply_cli(&mut cfg) {
        eprintln!("xcp-client: {e}");
        std::process::exit(2);
    }
    let headless = cfg.headless || std::env::args().any(|a| a == "--headless");
    let mut app = XcpApp {
        dock: DockState::new(vec![
            Tab::Connect,
            Tab::Measure,
            Tab::Table,
            Tab::Calibrate,
            Tab::Daq,
            Tab::Log,
        ]),
        sessions: Vec::new(),
        active: 0,
        auto_scroll: true,
        window_s: 5.0,
        record: false,
        record_file: "{date}_{time}_Demo.mf4".into(),
        record_dir: std::env::current_dir()
            .map(|d| d.display().to_string())
            .unwrap_or_else(|_| ".".into()),
        stop_at: None,
        zoom: ZoomMode::Box,
        zoom_from: None,
        reset_plot: false,
        view_x: None,
    };
    // Every --a2l is its own session; the session file's a2l comes first.
    let mut paths: Vec<std::path::PathBuf> = cfg.connection.a2l.iter().cloned().collect();
    paths.extend(arg_values("--a2l"));
    for path in &paths {
        // A missing or broken file must not leave the simulator's module in
        // place: its addresses would be read from the real server.
        if !path.is_file() {
            eprintln!("xcp-client: --a2l {}: no such file", path.display());
            std::process::exit(2);
        }
    }
    let count = paths.len().max(1);
    for k in 0..count {
        let mut s = Session::new();
        if let Some(kind) = cfg.kind() {
            s.set_kind(kind);
        }
        if let Some(t) = &cfg.connection.target {
            s.target = t.clone();
        }
        let c = &cfg.connection;
        if let Some(v) = &c.cto_id {
            s.cto_id = v.text();
        }
        if let Some(v) = &c.dto_id {
            s.dto_id = v.text();
        }
        if let Some(v) = c.extended {
            s.extended = v;
        }
        if let Some(v) = &c.mode {
            s.connect_mode = v.text();
        }
        if let Err(e) = s.opts() {
            eprintln!("xcp-client: bad connection setting: {e}");
            std::process::exit(2);
        }
        if let Some(path) = paths.get(k) {
            load_module(&mut s, path);
        }
        app.sessions.push(s);
    }
    if let Some(r) = &cfg.record {
        // The session file's record path is already absolute: show it as
        // folder + file name.
        let path = std::path::Path::new(&r.file);
        if let (Some(dir), Some(name)) = (path.parent(), path.file_name()) {
            app.record_dir = dir.display().to_string();
            app.record_file = name.to_string_lossy().into_owned();
        } else {
            app.record_file = r.file.clone();
        }
    }
    if headless {
        std::process::exit(run_headless(&app.sessions[0], &cfg));
    }
    if cfg.connection.connect {
        match startup(&app.sessions[0], &cfg) {
            Ok(selected) => {
                app.sessions[0].selected = selected;
                app.record = cfg.record.is_some();
                app.stop_at = cfg
                    .stop
                    .after_s
                    .map(|s| Instant::now() + Duration::from_secs_f64(s));
            }
            Err(e) => app.sessions[0]
                .shared
                .lock()
                .unwrap()
                .log(format!("config: {e}")),
        }
    }
    eframe::run_native(
        "xcp-client",
        eframe::NativeOptions::default(),
        Box::new(|_cc| Ok(Box::new(app))),
    )
}

impl XcpApp {
    fn cur(&self) -> &Session {
        &self.sessions[self.active]
    }
}

impl eframe::App for XcpApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.ctx().request_repaint_after(Duration::from_millis(50));
        if self.stop_at.is_some_and(|t| Instant::now() >= t) {
            self.stop_at = None;
            self.record = false;
            for s in &self.sessions {
                let _ = s.tx.send(Command::Stop);
                let _ = s.tx.send(Command::Record(None));
            }
        }
        if self.sessions.is_empty() {
            self.sessions.push(Session::new());
        }
        self.active = self.active.min(self.sessions.len() - 1);
        toolbar(ui, self);
        status_bar(ui, self);
        let mut dock = std::mem::replace(&mut self.dock, DockState::new(Vec::new()));
        DockArea::new(&mut dock).show_inside(ui, &mut Viewer { app: self });
        self.dock = dock;
    }
}

/// The A2L list: one row per session, click to select, ✖ to remove.
fn session_list_ui(ui: &mut egui::Ui, app: &mut XcpApp) {
    ui.horizontal(|ui| {
        ui.strong("Description files");
        if ui
            .button("➕ Add A2L or MAP")
            .on_hover_text("Each file is its own server connection")
            .clicked()
            && let Some(paths) = rfd::FileDialog::new().pick_files()
        {
            for path in paths {
                let mut s = Session::new();
                load_module(&mut s, &path);
                app.sessions.push(s);
            }
            app.active = app.sessions.len() - 1;
        }
        if ui
            .button("➕ Simulator")
            .on_hover_text("Add a session for the built-in demo slave")
            .clicked()
        {
            app.sessions.push(Session::new());
            app.active = app.sessions.len() - 1;
        }
    });
    let mut remove = None;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        egui::ScrollArea::vertical()
            .id_salt("sessions")
            .max_height(140.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (k, s) in app.sessions.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let connected = s.connected();
                        let dot = if connected {
                            egui::RichText::new("●")
                                .color(egui::Color32::from_rgb(0x2E, 0xA0, 0x5A))
                        } else {
                            egui::RichText::new("○").weak()
                        };
                        ui.label(dot);
                        let label = format!("{}  —  {} {}", s.name(), s.kind, s.target);
                        let r = ui.selectable_label(app.active == k, label);
                        if let Some(p) = &s.path {
                            r.clone().on_hover_text(p.display().to_string());
                        }
                        if r.clicked() {
                            app.active = k;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button("✖")
                                .on_hover_text("Disconnect and remove")
                                .clicked()
                            {
                                remove = Some(k);
                            }
                        });
                    });
                }
            });
    });
    if let Some(k) = remove {
        let s = app.sessions.remove(k);
        // The worker handles the Disconnect, then exits when the channel closes.
        let _ = s.tx.send(Command::Stop);
        let _ = s.tx.send(Command::Record(None));
        let _ = s.tx.send(Command::Disconnect);
        if app.sessions.is_empty() {
            app.sessions.push(Session::new());
        }
        if app.active >= k && app.active > 0 {
            app.active -= 1;
        }
    }
}

fn connect_ui(ui: &mut egui::Ui, app: &mut XcpApp) {
    session_list_ui(ui, app);
    ui.add_space(8.0);
    let active = app.active;
    let s = &mut app.sessions[active];
    ui.strong(format!("Settings for {}", s.name()));
    egui::Grid::new("connect_grid")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .show(ui, |ui| {
            ui.label("Transport:");
            let mut kind = s.kind.clone();
            egui::ComboBox::from_id_salt("transport")
                .selected_text(&kind)
                .show_ui(ui, |ui| {
                    for k in ["Simulator", "TCP", "Serial", "SocketCAN"] {
                        ui.selectable_value(&mut kind, k.into(), k);
                    }
                });
            if kind != s.kind {
                s.set_kind(&kind);
            }
            ui.end_row();

            ui.label(match s.kind.as_str() {
                "Serial" => "Serial port:",
                "SocketCAN" => "CAN interface:",
                "Simulator" => "Connection:",
                _ => "Host:port:",
            });
            match s.kind.as_str() {
                "Simulator" => {
                    ui.weak("built-in slave");
                }
                "TCP" => {
                    ui.text_edit_singleline(&mut s.target);
                }
                kind => {
                    let devices = list_devices(kind);
                    if devices.is_empty() {
                        ui.text_edit_singleline(&mut s.target);
                    } else {
                        egui::ComboBox::from_id_salt("device")
                            .selected_text(&s.target)
                            .show_ui(ui, |ui| {
                                for dev in &devices {
                                    ui.selectable_value(&mut s.target, dev.clone(), dev);
                                }
                            });
                    }
                }
            }
            ui.end_row();

            if s.kind == "SocketCAN" {
                ui.label("CTO CAN ID:");
                ui.add(egui::TextEdit::singleline(&mut s.cto_id).desired_width(100.0))
                    .on_hover_text("Commands, master -> slave (decimal or 0x hex)");
                ui.end_row();
                ui.label("DTO CAN ID:");
                ui.add(egui::TextEdit::singleline(&mut s.dto_id).desired_width(100.0))
                    .on_hover_text("Responses, events and DAQ, slave -> master");
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut s.extended, "29-bit extended IDs");
                ui.end_row();
            }

            ui.label("CONNECT mode:");
            ui.add(egui::TextEdit::singleline(&mut s.connect_mode).desired_width(100.0))
                .on_hover_text("Mode byte of the CONNECT command: 0x00 normal, 0x01 user defined");
            ui.end_row();
            if let Err(e) = s.opts() {
                ui.label("");
                ui.colored_label(egui::Color32::RED, format!("invalid {e}"));
                ui.end_row();
            }
        });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button("Connect").clicked() {
            connect(&mut app.sessions[active]);
        }
        if ui.button("Disconnect").clicked() {
            let _ = app.sessions[active].tx.send(Command::Disconnect);
        }
        ui.separator();
        if ui.button("Connect all").clicked() {
            for s in app.sessions.iter_mut().filter(|s| !s.connected()) {
                connect(s);
            }
        }
        if ui.button("Disconnect all").clicked() {
            for s in &app.sessions {
                let _ = s.tx.send(Command::Disconnect);
            }
        }
    });
}

fn connect(s: &mut Session) {
    let opts = match s.opts() {
        Ok(o) => o,
        Err(e) => {
            s.shared
                .lock()
                .unwrap()
                .log(format!("CONNECT: invalid {e}"));
            return;
        }
    };
    let module = s
        .shared
        .lock()
        .unwrap()
        .module
        .clone()
        .unwrap_or_else(simulator_module);
    if s.selected.len() != module.measurements.len() {
        s.selected = vec![false; module.measurements.len()];
    }
    let _ = s.tx.send(Command::Connect {
        kind: s.kind.clone(),
        target: s.target.clone(),
        module: Box::new(module),
        opts,
    });
}

fn start_selected(s: &Session) {
    let selected: Vec<usize> = s
        .selected
        .iter()
        .enumerate()
        .filter(|(_, on)| **on)
        .map(|(i, _)| i)
        .collect();
    if selected.is_empty() {
        s.shared
            .lock()
            .unwrap()
            .log("DAQ: no signals selected".into());
        return;
    }
    let _ = s.tx.send(Command::Start { selected });
}

/// Top bar: windows, the active session's connection, and DAQ for every
/// session. Wraps onto more rows when the window is narrow.
fn toolbar(ui: &mut egui::Ui, app: &mut XcpApp) {
    egui::Panel::top("toolbar")
        .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 4)))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.menu_button("Windows", |ui| {
                    // Each entry shows or hides its window; a closed one comes back here.
                    for tab in Tab::ALL {
                        let path = app.dock.find_tab(&tab);
                        let mut open = path.is_some();
                        if ui.checkbox(&mut open, tab.title()).changed() {
                            match path {
                                Some(p) => {
                                    app.dock.remove_tab(p);
                                }
                                None => app.dock.push_to_first_leaf(tab),
                            }
                        }
                    }
                });
                ui.separator();
                // Connection group: which server, and connect or disconnect it.
                ui.horizontal(|ui| {
                    if app.sessions.len() > 1 {
                        let names: Vec<String> = app.sessions.iter().map(Session::name).collect();
                        egui::ComboBox::from_id_salt("active_session")
                            .selected_text(&names[app.active])
                            .show_ui(ui, |ui| {
                                for (k, n) in names.iter().enumerate() {
                                    ui.selectable_value(&mut app.active, k, n);
                                }
                            });
                    }
                    let s = &mut app.sessions[app.active];
                    if s.connected() {
                        if ui.button("⏏ Disconnect").clicked() {
                            let _ = s.tx.send(Command::Disconnect);
                        }
                    } else if ui.button("🔗 Connect").clicked() {
                        connect(s);
                    }
                });
                ui.separator();
                // DAQ group: starts every connected server that has signals selected.
                ui.horizontal(|ui| {
                    let any_connected = app.sessions.iter().any(Session::connected);
                    let running = app
                        .sessions
                        .iter()
                        .any(|s| s.shared.lock().unwrap().daq_running);
                    ui.add_enabled_ui(any_connected, |ui| {
                        if running {
                            if ui.button("⏹ Stop DAQ").clicked() {
                                for s in &app.sessions {
                                    let _ = s.tx.send(Command::Stop);
                                }
                            }
                        } else if ui
                            .button("▶ Start DAQ")
                            .on_hover_text(
                                "Start DAQ on every connected server with signals selected",
                            )
                            .clicked()
                        {
                            for s in &app.sessions {
                                if s.connected() && s.selected.iter().any(|on| *on) {
                                    start_selected(s);
                                }
                            }
                        }
                    });
                });
            });
        });
}

fn status_bar(ui: &mut egui::Ui, app: &XcpApp) {
    let s = app.cur();
    let status = s.shared.lock().unwrap().status.clone();
    let connected = status.starts_with("connected");
    let fill = if connected {
        egui::Color32::from_rgb(0x1F, 0x5E, 0x3B) // evergreen
    } else {
        egui::Color32::from_rgb(0x8A, 0x2B, 0x1A) // burnt red
    };
    let up = app.sessions.iter().filter(|s| s.connected()).count();
    egui::Panel::bottom("status_bar")
        .frame(
            egui::Frame::new()
                .fill(fill)
                .inner_margin(egui::Margin::symmetric(8, 4)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let icon = if connected { "🔗" } else { "⛔" };
                ui.colored_label(egui::Color32::WHITE, icon)
                    .on_hover_text(if connected {
                        "connected"
                    } else {
                        "disconnected"
                    });
                ui.colored_label(egui::Color32::WHITE, &status);
                ui.separator();
                let label = ui.colored_label(egui::Color32::WHITE, format!("A2L: {}", s.name()));
                if let Some(p) = &s.path {
                    label.on_hover_text(p.display().to_string());
                }
                if app.sessions.len() > 1 {
                    ui.separator();
                    ui.colored_label(
                        egui::Color32::WHITE,
                        format!("{up}/{} servers connected", app.sessions.len()),
                    );
                }
            });
        });
}

/// Every session with a loaded module, paired with its index.
fn loaded(app: &XcpApp) -> Vec<(usize, Module)> {
    app.sessions
        .iter()
        .enumerate()
        .filter_map(|(k, s)| s.shared.lock().unwrap().module.clone().map(|m| (k, m)))
        .collect()
}

/// Recording file for one session; prefixed with its stem when several run.
fn record_path_for(app: &XcpApp, k: usize) -> String {
    let path = record_path(app);
    if app.sessions.len() < 2 {
        return path;
    }
    let p = std::path::Path::new(&path);
    let file = p.file_name().unwrap_or_default().to_string_lossy();
    p.with_file_name(format!("{}_{file}", app.sessions[k].stem()))
        .display()
        .to_string()
}

/// Y axes a signal can be plotted on; each autoscales on its own.
const AXES: [(&str, egui_plot::HPlacement); 4] = [
    ("L1", egui_plot::HPlacement::Left),
    ("L2", egui_plot::HPlacement::Left),
    ("R1", egui_plot::HPlacement::Right),
    ("R2", egui_plot::HPlacement::Right),
];

fn measure_ui(ui: &mut egui::Ui, app: &mut XcpApp) {
    let modules = loaded(app);
    if modules.is_empty() {
        ui.label("Connect and load an A2L first.");
        return;
    }
    for (k, module) in &modules {
        let s = &mut app.sessions[*k];
        let n = module.measurements.len();
        if s.selected.len() != n {
            s.selected.resize(n, false);
        }
        if s.axes.len() != n {
            // Signals preselected from the command line start on Left 1.
            s.axes = s
                .selected
                .iter()
                .map(|on| [*on, false, false, false])
                .collect();
        }
    }
    let before: Vec<Vec<bool>> = app.sessions.iter().map(|s| s.selected.clone()).collect();
    measure_controls(ui, app);
    ui.separator();
    channel_table(ui, app, &modules);
    // A signal added or removed while DAQ runs: stop and start again with the new list.
    for (s, was) in app.sessions.iter().zip(&before) {
        if s.selected != *was && s.shared.lock().unwrap().daq_running {
            let _ = s.tx.send(Command::Stop);
            if s.selected.iter().any(|on| *on) {
                start_selected(s);
            }
        }
    }
    measure_plot(ui, app, &modules);
}

/// The Measure tab's control strip: view, zoom and recording groups. Each
/// group stays together and the strip wraps onto more rows when narrow.
fn measure_controls(ui: &mut egui::Ui, app: &mut XcpApp) {
    ui.horizontal_wrapped(|ui| {
        // View: time window and history depth.
        ui.horizontal(|ui| {
            ui.checkbox(&mut app.auto_scroll, "Auto scroll");
            ui.add_enabled(
                app.auto_scroll,
                egui::DragValue::new(&mut app.window_s)
                    .range(0.5..=600.0)
                    .speed(0.5)
                    .suffix(" s"),
            );
            ui.label("Samples");
            let mut max = app.sessions[app.active].shared.lock().unwrap().max_samples;
            if ui
                .add(
                    egui::DragValue::new(&mut max)
                        .range(10..=1_000_000)
                        .speed(10),
                )
                .on_hover_text("Samples kept per measurement")
                .changed()
            {
                for s in &app.sessions {
                    s.shared.lock().unwrap().max_samples = max;
                }
            }
        });
        ui.separator();
        // Zoom: what a drag on the plot does.
        ui.horizontal(|ui| {
            ui.label("Zoom:");
            for (mode, text, tip) in [
                (
                    ZoomMode::Box,
                    "⬚ Box",
                    "Drag a rectangle to zoom time and value",
                ),
                (
                    ZoomMode::Horizontal,
                    "↔ Time",
                    "Drag to zoom the time axis only",
                ),
                (
                    ZoomMode::Vertical,
                    "↕ Value",
                    "Drag to zoom the value axis only",
                ),
                (ZoomMode::Pan, "✋ Pan", "Drag to pan"),
            ] {
                ui.selectable_value(&mut app.zoom, mode, text)
                    .on_hover_text(tip);
            }
            if ui
                .button("⟲ Fit")
                .on_hover_text("Fit to the data and follow new samples")
                .clicked()
            {
                app.reset_plot = true;
                app.auto_scroll = true;
            }
        });
        ui.separator();
        // Recording: MDF 4 file per server.
        ui.horizontal(|ui| {
            if ui
                .checkbox(&mut app.record, "Record")
                .on_hover_text("Log DAQ samples to an MDF 4 file per server")
                .changed()
            {
                for k in 0..app.sessions.len() {
                    let file = app.record.then(|| record_path_for(app, k));
                    let _ = app.sessions[k].tx.send(Command::Record(file));
                }
            }
            ui.label("Folder");
            ui.add_enabled(
                !app.record,
                egui::TextEdit::singleline(&mut app.record_dir).desired_width(180.0),
            )
            .on_hover_text("Save folder; defaults to where xcp-client was started");
            ui.label("File");
            ui.add_enabled(
                !app.record,
                egui::TextEdit::singleline(&mut app.record_file).desired_width(180.0),
            )
            .on_hover_text("{date} {time} {datetime} are substituted when recording starts");
        });
        let recording: Vec<String> = app
            .sessions
            .iter()
            .filter_map(|s| s.shared.lock().unwrap().recording.clone())
            .collect();
        for f in recording {
            ui.colored_label(egui::Color32::RED, format!("● {f}"));
        }
    });
}

/// Channel list: one row per measurement with Left 1, Left 2, Right 1 and
/// Right 2 axis checkboxes, the DAQ checkbox, then name, address and value.
fn channel_table(ui: &mut egui::Ui, app: &mut XcpApp, modules: &[(usize, Module)]) {
    let total: usize = modules.iter().map(|(_, m)| m.measurements.len()).sum();
    ui.horizontal_wrapped(|ui| {
        ui.label("Signals:");
        if ui
            .button("All")
            .on_hover_text("Acquire every signal")
            .clicked()
        {
            for s in &mut app.sessions {
                s.selected.fill(true);
            }
        }
        if ui
            .button("None")
            .on_hover_text("Clear every signal and axis")
            .clicked()
        {
            for s in &mut app.sessions {
                s.selected.fill(false);
                s.axes.fill([false; 4]);
            }
        }
        let n: usize = app
            .sessions
            .iter()
            .map(|s| s.selected.iter().filter(|on| **on).count())
            .sum();
        ui.weak(format!("{n} of {total} acquired"));
    });
    egui::ScrollArea::both()
        .id_salt("channels")
        .max_height(180.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            egui::Grid::new("channel_table")
                .num_columns(9)
                .striped(true)
                .spacing([12.0, 2.0])
                .show(ui, |ui| {
                    for (name, _) in AXES {
                        ui.strong(name)
                            .on_hover_text(format!("Plot on the {} Y axis", axis_title(name)));
                    }
                    ui.strong("DAQ")
                        .on_hover_text("Acquire this signal (for the table and recording)");
                    for h in ["Signal", "Address", "Type", "Value"] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    for (k, module) in modules {
                        let stem = app.sessions[*k].stem();
                        let values = app.sessions[*k].shared.lock().unwrap().values.clone();
                        let s = &mut app.sessions[*k];
                        for (i, m) in module.measurements.iter().enumerate() {
                            for a in 0..AXES.len() {
                                if ui.checkbox(&mut s.axes[i][a], "").changed() && s.axes[i][a] {
                                    // Plotting needs samples: acquire it too.
                                    s.selected[i] = true;
                                }
                            }
                            if ui.checkbox(&mut s.selected[i], "").changed() && !s.selected[i] {
                                s.axes[i] = [false; 4];
                            }
                            ui.label(format!("{stem}:{}", m.name));
                            ui.monospace(format!("0x{:08X}", m.address));
                            ui.label(&m.datatype);
                            match values.get(&i) {
                                Some(v) => ui.monospace(format!("{v:.4} {}", m.unit)),
                                None => ui.weak("—"),
                            };
                            ui.end_row();
                        }
                    }
                });
        });
}

fn axis_title(short: &str) -> &'static str {
    match short {
        "L1" => "Left 1",
        "L2" => "Left 2",
        "R1" => "Right 1",
        _ => "Right 2",
    }
}

/// Plot every signal on the axes ticked for it. Each axis maps its own
/// autoscaled value range onto the plot's 0..1 height, so signals with
/// different scales share one time axis; an axis with no signal is hidden.
fn measure_plot(ui: &mut egui::Ui, app: &mut XcpApp, modules: &[(usize, Module)]) {
    // (axis, line name, points) for every ticked signal with samples.
    let mut lines: Vec<(usize, String, Vec<[f64; 2]>)> = Vec::new();
    for (k, module) in modules {
        let s = &app.sessions[*k];
        let stem = s.stem();
        let g = s.shared.lock().unwrap();
        for (i, m) in module.measurements.iter().enumerate() {
            let Some(pts) = g.samples.get(&i) else {
                continue;
            };
            for (a, (short, _)) in AXES.iter().enumerate() {
                if s.axes[i][a] {
                    lines.push((a, format!("{stem}:{} [{short}]", m.name), pts.clone()));
                }
            }
        }
    }
    let latest = lines
        .iter()
        .filter_map(|(_, _, pts)| pts.last().map(|p| p[0]))
        .reduce(f64::max);
    let auto_scroll = app.auto_scroll;
    let window_s = app.window_s;
    // Time span the axes autoscale over: the followed window, else last frame's view.
    let span = match (auto_scroll, latest) {
        (true, Some(t)) => Some(((t - window_s).max(0.0), t.max(window_s))),
        _ => app.view_x,
    };
    let mut ranges: [Option<(f64, f64)>; 4] = [None; 4];
    for (a, _, pts) in &lines {
        for p in pts {
            if span.is_some_and(|(x0, x1)| p[0] < x0 || p[0] > x1) {
                continue;
            }
            let r = ranges[*a].get_or_insert((p[1], p[1]));
            r.0 = r.0.min(p[1]);
            r.1 = r.1.max(p[1]);
        }
    }
    let ranges: [(f64, f64); 4] = ranges.map(|r| match r {
        Some((lo, hi)) if hi - lo > 1e-12 => (lo, hi),
        Some((lo, _)) => (lo - 0.5, lo + 0.5),
        None => (0.0, 1.0),
    });
    let used: Vec<usize> = (0..AXES.len())
        .filter(|a| lines.iter().any(|(b, _, _)| b == a))
        .collect();
    let mut hints: Vec<egui_plot::AxisHints> = used
        .iter()
        .map(|&a| {
            let (lo, hi) = ranges[a];
            egui_plot::AxisHints::new_y()
                .label(axis_title(AXES[a].0))
                .placement(AXES[a].1)
                .formatter(move |mark, _| {
                    let step = mark.step_size * (hi - lo);
                    let dec = (-step.log10().floor()).clamp(0.0, 9.0) as usize;
                    format!("{:.dec$}", lo + mark.value * (hi - lo))
                })
        })
        .collect();
    if hints.is_empty() {
        hints.push(egui_plot::AxisHints::new_y());
    }
    let zoom = app.zoom;
    let hover_ranges = ranges;
    let mut plot_cfg = Plot::new("meas")
        .height(ui.available_height().max(160.0))
        .custom_y_axes(hints)
        .label_formatter(move |pos| {
            let (name, p) = match pos {
                egui_plot::HoverPosition::NearDataPoint {
                    plot_name,
                    position,
                    ..
                } => (*plot_name, *position),
                egui_plot::HoverPosition::Elsewhere { position } => ("", *position),
            };
            let a = AXES
                .iter()
                .position(|(s, _)| name.ends_with(&format!("[{s}]")))?;
            let (lo, hi) = hover_ranges[a];
            Some(format!(
                "{name}\nt = {:.3} s\n{:.4}",
                p.x,
                lo + p.y * (hi - lo)
            ))
        })
        .allow_boxed_zoom(false)
        .allow_drag(zoom == ZoomMode::Pan)
        .allow_zoom(match zoom {
            ZoomMode::Horizontal => [true, false],
            ZoomMode::Vertical => [false, true],
            _ => [true, true],
        });
    if std::mem::take(&mut app.reset_plot) {
        plot_cfg = plot_cfg.reset();
    }
    let mut zoom_from = app.zoom_from;
    let mut zoomed = false;
    let shown = plot_cfg.show(ui, |plot| {
        for (a, name, pts) in lines {
            let (lo, hi) = ranges[a];
            let norm: Vec<[f64; 2]> = pts
                .iter()
                .map(|p| [p[0], (p[1] - lo) / (hi - lo)])
                .collect();
            plot.line(Line::new(name, PlotPoints::from(norm)));
        }
        if auto_scroll {
            // Follow the newest sample; every axis fills the plot height.
            if let Some((x0, x1)) = span {
                plot.set_plot_bounds_x(x0..=x1);
            }
            plot.set_plot_bounds_y(-0.05..=1.05);
            plot.set_auto_bounds([false, false]);
        }
        if zoom != ZoomMode::Pan {
            zoomed = drag_zoom(plot, zoom, &mut zoom_from);
        }
    });
    let b = shown.transform.bounds();
    app.view_x = Some((b.min()[0], b.max()[0]));
    app.zoom_from = zoom_from;
    if zoomed {
        app.auto_scroll = false;
    }
    // Panning or zooming the time axis by hand stops following the clock.
    let r = &shown.response;
    if r.dragged() || (r.hovered() && ui.input(|i| i.smooth_scroll_delta != egui::Vec2::ZERO)) {
        app.auto_scroll = false;
    }
}

/// The selected measurements' latest values as a table.
fn table_ui(ui: &mut egui::Ui, app: &mut XcpApp) {
    let modules = loaded(app);
    let mut rows = 0;
    egui::ScrollArea::both().id_salt("table").show(ui, |ui| {
        egui::Grid::new("value_table")
            .num_columns(5)
            .striped(true)
            .spacing([24.0, 4.0])
            .show(ui, |ui| {
                for h in ["Signal", "Value", "Unit", "Time (s)", "Samples"] {
                    ui.strong(h);
                }
                ui.end_row();
                for (k, module) in &modules {
                    let s = &app.sessions[*k];
                    let stem = s.stem();
                    let g = s.shared.lock().unwrap();
                    for (i, m) in module.measurements.iter().enumerate() {
                        if !s.selected.get(i).copied().unwrap_or(false) {
                            continue;
                        }
                        rows += 1;
                        let pts = g.samples.get(&i);
                        ui.label(format!("{stem}:{}", m.name));
                        match g.values.get(&i) {
                            Some(v) => ui.monospace(format!("{v:.4}")),
                            None => ui.weak("—"),
                        };
                        ui.label(&m.unit);
                        match pts.and_then(|p| p.last()) {
                            Some(p) => ui.monospace(format!("{:.3}", p[0])),
                            None => ui.weak("—"),
                        };
                        ui.monospace(format!("{}", pts.map_or(0, Vec::len)));
                        ui.end_row();
                    }
                }
            });
        if rows == 0 {
            ui.label("Select measurements on the Measure tab.");
        }
    });
}

/// Left-drag zoom on the plot: draw the selection while dragging and apply
/// it on release. Returns true when the view was zoomed.
fn drag_zoom(plot: &mut egui_plot::PlotUi, mode: ZoomMode, from: &mut Option<PlotPoint>) -> bool {
    let (started, dragging, stopped) = {
        let r = plot.response();
        (
            r.drag_started_by(egui::PointerButton::Primary),
            r.dragged_by(egui::PointerButton::Primary),
            r.drag_stopped_by(egui::PointerButton::Primary),
        )
    };
    if started {
        // egui reports the drag only after the pointer has moved; anchor the
        // selection where the button went down, not where the drag was noticed.
        let origin = plot.ctx().input(|i| i.pointer.press_origin());
        *from = origin
            .map(|p| plot.transform().value_from_position(p))
            .or_else(|| plot.pointer_coordinate());
    }
    let (Some(a), Some(b)) = (*from, plot.pointer_coordinate()) else {
        if stopped {
            *from = None;
        }
        return false;
    };
    let view = plot.plot_bounds();
    let (x0, x1) = match mode {
        ZoomMode::Vertical => (view.min()[0], view.max()[0]),
        _ => (a.x.min(b.x), a.x.max(b.x)),
    };
    let (y0, y1) = match mode {
        ZoomMode::Horizontal => (view.min()[1], view.max()[1]),
        _ => (a.y.min(b.y), a.y.max(b.y)),
    };
    if dragging {
        // Hold the view still: auto-fit would chase the selection polygon.
        plot.set_auto_bounds([false, false]);
        plot.polygon(
            Polygon::new(
                "zoom",
                PlotPoints::from(vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]),
            )
            .fill_color(egui::Color32::from_rgba_unmultiplied(120, 160, 255, 40))
            .allow_hover(false),
        );
    }
    if !stopped {
        return false;
    }
    *from = None;
    // Ignore clicks and slivers: need a few pixels of drag on the zoomed axis.
    let px = plot.transform().dpos_dvalue();
    let wide = ((x1 - x0) * px[0]).abs() > 4.0;
    let tall = ((y1 - y0) * px[1]).abs() > 4.0;
    let ok = match mode {
        ZoomMode::Horizontal => wide,
        ZoomMode::Vertical => tall,
        _ => wide && tall,
    };
    if ok {
        plot.set_plot_bounds_x(x0..=x1);
        plot.set_plot_bounds_y(y0..=y1);
        plot.set_auto_bounds([false, false]);
    }
    ok
}

fn cal_ui(ui: &mut egui::Ui, app: &mut XcpApp) {
    let mut any = false;
    egui::ScrollArea::vertical().id_salt("cal").show(ui, |ui| {
        for s in &mut app.sessions {
            let (chars, read, gen_) = {
                let g = s.shared.lock().unwrap();
                let chars: Vec<Characteristic> = g
                    .module
                    .as_ref()
                    .map(|m| m.characteristics.clone())
                    .unwrap_or_default();
                (chars, g.cal_read.clone(), g.cal_gen)
            };
            if chars.is_empty() {
                continue;
            }
            any = true;
            // New values read from the server replace the text boxes.
            if gen_ != s.cal_gen {
                s.cal_gen = gen_;
                for (i, v) in read.iter().enumerate() {
                    if let Some(v) = v {
                        s.cal_text.insert(i, format!("{v}"));
                    }
                }
            }
            let stem = s.stem();
            for (i, c) in chars.iter().enumerate() {
                let text = s.cal_text.entry(i).or_insert_with(|| "0".into());
                ui.horizontal(|ui| {
                    ui.label(format!("{stem}:{} ({})", c.name, c.datatype));
                    ui.add(egui::TextEdit::singleline(text).id_salt((&stem, i)));
                    if ui.button("Write").clicked() {
                        let _ = s.tx.send(Command::Write {
                            index: i,
                            text: text.clone(),
                        });
                    }
                    match read.get(i).copied().flatten() {
                        Some(v) => ui.weak(format!("read {v}")),
                        None => ui.weak("not read"),
                    };
                });
                if c.length > datatype_size(&c.datatype) {
                    ui.label(format!(
                        "array of {} bytes at 0x{:08X}; the value writes the first element",
                        c.length, c.address
                    ));
                }
            }
        }
    });
    if !any {
        ui.label("No characteristics in the A2L.");
    }
}

fn daq_ui(ui: &mut egui::Ui, app: &mut XcpApp) {
    let active = app.active;
    let g = app.sessions[active].shared.lock().unwrap();
    ui.label("Events");
    for ev in &g.events {
        ui.label(ev);
    }
    ui.separator();
    for line in &g.daq_lines {
        ui.label(line);
    }
}

fn log_ui(ui: &mut egui::Ui, app: &mut XcpApp) {
    let active = app.active;
    let log = app.sessions[active].shared.lock().unwrap().log.clone();
    egui::ScrollArea::vertical().show(ui, |ui| {
        for line in log.iter().rev().take(200) {
            ui.label(line);
        }
    });
}

fn simulator_module() -> Module {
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

/// The recording file: the file name pattern inside the save folder (an
/// absolute file name is used as it is).
fn record_path(app: &XcpApp) -> String {
    let dir = app.record_dir.trim();
    if dir.is_empty() {
        return app.record_file.clone();
    }
    std::path::Path::new(dir)
        .join(&app.record_file)
        .display()
        .to_string()
}

/// Default target text for a transport with no enumerable devices.
fn default_target(kind: &str) -> &'static str {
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
fn list_devices(kind: &str) -> Vec<String> {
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
fn load_module(app: &mut Session, path: &std::path::Path) {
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
        Ok(module) => {
            app.selected = vec![false; module.measurements.len()];
            app.axes.clear();
            app.cal_text.clear();
            let mut g = app.shared.lock().unwrap();
            g.log(format!(
                "loaded {} measurements from {path_s}",
                module.measurements.len()
            ));
            g.module = Some(module);
            drop(g);
            app.path = Some(path.to_path_buf());
        }
        Err(e) => app.shared.lock().unwrap().log(format!("A2L: {e}")),
    }
}

/// The first `--<name>=<value>` or `--<name> <value>` on the command line.
/// Command-line connection settings override the session file's.
fn apply_cli(cfg: &mut config::Config) -> Result<(), String> {
    let text = |name: &str| arg_value(name).map(|p| p.display().to_string());
    let c = &mut cfg.connection;
    if let Some(t) = text("--transport") {
        config::transport_kind(&t)?;
        c.transport = Some(t);
    }
    if let Some(t) = text("--target") {
        c.target = Some(t);
    }
    for (flag, slot) in [
        ("--cto-id", &mut c.cto_id),
        ("--dto-id", &mut c.dto_id),
        ("--mode", &mut c.mode),
    ] {
        if let Some(t) = text(flag) {
            parse_int(&t).ok_or(format!("{flag} {t:?}: not a number"))?;
            *slot = Some(config::IntOrText::Text(t));
        }
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--extended") {
        c.extended = Some(true);
    }
    if args.iter().any(|a| a == "--connect") {
        c.connect = true;
    }
    Ok(())
}

fn arg_value(name: &str) -> Option<std::path::PathBuf> {
    arg_values(name).into_iter().next()
}

/// Every `--<name>=<value>` or `--<name> <value>` on the command line, in order.
fn arg_values(name: &str) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut args = std::env::args().skip(1);
    let prefix = format!("{name}=");
    while let Some(a) = args.next() {
        if let Some(p) = a.strip_prefix(&prefix) {
            out.push(p.into());
        } else if a == name
            && let Some(v) = args.next()
        {
            out.push(v.into());
        }
    }
    out
}

/// Queue the session's connect, writes, recording and DAQ start on the
/// worker; it runs them in order. Returns the selection as GUI checkboxes.
fn startup(app: &Session, cfg: &config::Config) -> Result<Vec<bool>, String> {
    let mut module = app
        .shared
        .lock()
        .unwrap()
        .module
        .clone()
        .unwrap_or_else(simulator_module);
    if cfg.measure.calibrations {
        config::add_calibrations(&mut module);
    }
    let selected = config::select(&module, &cfg.measure.signals)?;
    let mut writes = Vec::new();
    for w in &cfg.write {
        let index = module
            .characteristics
            .iter()
            .position(|c| c.name == w.name)
            .ok_or_else(|| format!("characteristic {:?} is not in the A2L", w.name))?;
        writes.push(Command::Write {
            index,
            text: w.value.to_string(),
        });
    }
    let mut mask = vec![false; module.measurements.len()];
    for i in &selected {
        mask[*i] = true;
    }
    let opts = app.opts()?;
    let _ = app.tx.send(Command::Connect {
        kind: app.kind.clone(),
        target: app.target.clone(),
        module: Box::new(module),
        opts,
    });
    for w in writes {
        let _ = app.tx.send(w);
    }
    if cfg.headless {
        let _ = app.tx.send(Command::Status);
    }
    for r in &cfg.read {
        let address = match &r.address {
            Some(a) => Some(a.addr()?),
            None => None,
        };
        let _ = app.tx.send(Command::Read {
            name: r.name.clone(),
            address,
            size: r.size,
        });
    }
    if let Some(r) = &cfg.record {
        let _ = app.tx.send(Command::Record(Some(r.file.clone())));
    }
    if cfg.measure.start {
        let _ = app.tx.send(Command::Start { selected });
    }
    Ok(mask)
}

/// Run the session without a window, printing the log. Returns the exit code.
fn run_headless(app: &Session, cfg: &config::Config) -> i32 {
    let mut printed = 0;
    let print_log = |printed: &mut usize| {
        let g = app.shared.lock().unwrap();
        // The log drops its oldest lines when long; never index past it.
        *printed = (*printed).min(g.log.len());
        for line in &g.log[*printed..] {
            println!("{line}");
        }
        *printed = g.log.len();
    };
    print_log(&mut printed);
    let selected: Vec<usize> = match startup(app, cfg) {
        Ok(mask) => (0..mask.len()).filter(|i| mask[*i]).collect(),
        Err(e) => {
            eprintln!("xcp-client: {e}");
            return 2;
        }
    };
    // SIGINT/SIGTERM end the run like [stop] after_s, so the MDF is finished;
    // SIGHUP closes the current MDF and restarts DAQ into a new one.
    let quit = Arc::new(AtomicBool::new(false));
    let hup = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        let _ = signal_hook::flag::register(sig, Arc::clone(&quit));
    }
    // A parent process cannot send Ctrl-C on every platform; closing the pipe
    // it holds ends the run the same way.
    if std::env::args().any(|a| a == "--stop-on-stdin-close") {
        let quit = Arc::clone(&quit);
        thread::spawn(move || {
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
            quit.store(true, Ordering::Relaxed);
        });
    }
    // Windows has no SIGHUP.
    #[cfg(unix)]
    let _ = signal_hook::flag::register(signal_hook::consts::SIGHUP, Arc::clone(&hup));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        thread::sleep(Duration::from_millis(100));
        print_log(&mut printed);
        let g = app.shared.lock().unwrap();
        if g.status.starts_with("connected") {
            break;
        }
        if quit.load(Ordering::Relaxed) {
            println!("interrupted before connecting");
            return 1;
        }
        if Instant::now() >= deadline
            || g.log
                .iter()
                .any(|l| l.contains("failed") || l.starts_with("transport:"))
        {
            eprintln!(
                "xcp-client: could not connect to {} {}",
                app.kind, app.target
            );
            return 1;
        }
    }
    let end = cfg
        .stop
        .after_s
        .map(|s| Instant::now() + Duration::from_secs_f64(s));
    if end.is_none() {
        println!("running until Ctrl-C ([stop] after_s not set)");
    }
    while end.is_none_or(|t| Instant::now() < t) {
        if quit.load(Ordering::Relaxed) {
            println!("interrupted; stopping");
            break;
        }
        if hup.swap(false, Ordering::Relaxed) {
            println!("SIGHUP: restarting DAQ and recording");
            let _ = app.tx.send(Command::Stop);
            let _ = app.tx.send(Command::Record(None));
            if let Some(r) = &cfg.record {
                let _ = app.tx.send(Command::Record(Some(r.file.clone())));
            }
            let _ = app.tx.send(Command::Start {
                selected: selected.clone(),
            });
        }
        thread::sleep(Duration::from_millis(100));
        print_log(&mut printed);
    }
    let _ = app.tx.send(Command::Stop);
    let _ = app.tx.send(Command::Record(None));
    let _ = app.tx.send(Command::Disconnect);
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && app.shared.lock().unwrap().status != "disconnected" {
        thread::sleep(Duration::from_millis(50));
    }
    print_log(&mut printed);
    0
}

fn open_transport(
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
        _ => Ok(Box::new(MockTransport::new(MockConfig::default()))),
    }
}

fn worker(rx: std::sync::mpsc::Receiver<Command>, shared: Arc<Mutex<Shared>>) {
    let mut master: Option<XcpMaster> = None;
    let mut decoder: Option<DaqDecoder> = None;
    let mut module: Option<Module> = None;
    let mut record: Option<String> = None;
    let mut rec = Recorder::default();
    let mut running: Vec<usize> = Vec::new();
    loop {
        loop {
            let cmd = match rx.try_recv() {
                Ok(cmd) => cmd,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                // The session was removed: its Disconnect has run already.
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    rec.stop(&shared);
                    return;
                }
            };
            match cmd {
                Command::Disconnect => {
                    if let Some(m) = master.as_mut() {
                        let _ = m.disconnect();
                    }
                    master = None;
                    decoder = None;
                    rec.stop(&shared);
                    shared.lock().unwrap().daq_running = false;
                    shared.lock().unwrap().status = "disconnected".into();
                }
                Command::Connect {
                    kind,
                    target,
                    module: loaded,
                    opts,
                } => {
                    module = Some((*loaded).clone());
                    decoder = None;
                    match open_transport(&kind, &target, &opts) {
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
                                    let mut g = shared.lock().unwrap();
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
                                    g.t0 = None;
                                    g.samples.clear();
                                }
                                Err(e) => {
                                    shared.lock().unwrap().log(format!("CONNECT failed: {e}"))
                                }
                            }
                            master = Some(m);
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
                            decoder = Some(DaqDecoder::new(built));
                            drop(g);
                            running = selected.clone();
                            if let Some(p) = record.as_deref() {
                                rec.start(p, module, &selected, &shared);
                            }
                        }
                        Err(e) => shared.lock().unwrap().log(format!("DAQ: {e}")),
                    }
                }
                Command::Stop => {
                    let Some(m) = master.as_mut() else { continue };
                    let result = DaqPlan::stop(m);
                    decoder = None;
                    rec.stop(&shared);
                    let mut g = shared.lock().unwrap();
                    g.daq_running = false;
                    match result {
                        Ok(()) => g.log("DAQ stopped".into()),
                        Err(e) => g.log(format!("DAQ stop: {e}")),
                    }
                }
                Command::Record(pattern) => {
                    record = pattern;
                    match (&record, decoder.is_some(), module.as_ref()) {
                        (None, _, _) => rec.stop(&shared),
                        (Some(p), true, Some(m)) if rec.writer.is_none() => {
                            rec.start(p, m, &running, &shared);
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
                            Ok(()) => shared
                                .lock()
                                .unwrap()
                                .log(format!("DOWNLOAD {} = {text}", c.name)),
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
        if let (Some(m), Some(plan)) = (master.as_mut(), decoder.as_mut()) {
            if m.poll(Duration::from_millis(20)).is_ok() {
                let mut samples = Vec::new();
                while let Some((when, pkt)) = m.pop_dto() {
                    plan.decode(&pkt, &mut samples);
                    let _ = when;
                }
                if !samples.is_empty() {
                    let mut g = shared.lock().unwrap();
                    let t0 = *g.t0.get_or_insert_with(Instant::now);
                    let module = g.module.clone();
                    for s in samples {
                        let t = t0.elapsed().as_secs_f64();
                        let dtype = module
                            .as_ref()
                            .and_then(|mod_| mod_.measurements.get(s.id))
                            .map(|m| m.datatype.clone())
                            .unwrap_or_else(|| "ULONG".into());
                        let le = module.as_ref().map(|m| m.little_endian).unwrap_or(true);
                        let v = decode_value(&s.data, &dtype, le);
                        g.values.insert(s.id, v);
                        rec.write(s.id, t, v, &mut g);
                        let max = g.max_samples;
                        let series = g.samples.entry(s.id).or_default();
                        series.push([t, v]);
                        if series.len() > max {
                            series.drain(0..series.len() - max);
                        }
                    }
                }
            }
        } else {
            thread::sleep(Duration::from_millis(20));
        }
    }
}

/// The open MDF recording and the measurement id -> channel group map.
#[derive(Default)]
struct Recorder {
    writer: Option<mdf::MdfWriter>,
    index: HashMap<usize, usize>,
    /// Plot time of the first recorded sample; MDF time is relative to it.
    t_start: Option<f64>,
}

impl Recorder {
    fn start(
        &mut self,
        pattern: &str,
        module: &Module,
        selected: &[usize],
        shared: &Mutex<Shared>,
    ) {
        self.stop(shared);
        let now = chrono::Local::now();
        let file = mdf::expand_filename(pattern, &now);
        let signals: Vec<mdf::MdfSignal> = selected
            .iter()
            .filter_map(|i| module.measurements.get(*i))
            .map(|m| mdf::MdfSignal {
                name: m.name.clone(),
                unit: m.unit.clone(),
            })
            .collect();
        let start_ns = now.timestamp_nanos_opt().unwrap_or(0).max(0) as u64;
        let tz_min = (now.offset().local_minus_utc() / 60) as i16;
        let mut g = shared.lock().unwrap();
        match mdf::MdfWriter::create(std::path::Path::new(&file), &signals, start_ns, tz_min) {
            Ok(w) => {
                self.writer = Some(w);
                self.index = selected.iter().enumerate().map(|(k, i)| (*i, k)).collect();
                self.t_start = None;
                g.log(format!("recording to {file}"));
                g.recording = Some(file);
            }
            Err(e) => g.log(format!("record {file}: {e}")),
        }
    }

    fn write(&mut self, id: usize, t: f64, v: f64, g: &mut Shared) {
        let (Some(w), Some(k)) = (self.writer.as_mut(), self.index.get(&id)) else {
            return;
        };
        let t0 = *self.t_start.get_or_insert(t);
        if let Err(e) = w.write(*k, t - t0, v) {
            g.log(format!("record: {e}"));
            self.writer = None;
            g.recording = None;
        }
    }

    fn stop(&mut self, shared: &Mutex<Shared>) {
        let Some(w) = self.writer.take() else { return };
        let mut g = shared.lock().unwrap();
        let file = g.recording.take().unwrap_or_default();
        match w.finish() {
            Ok(n) => g.log(format!("recorded {n} samples to {file}")),
            Err(e) => g.log(format!("record {file}: {e}")),
        }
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

//! The screens of the client.

use std::time::{Duration, Instant};

use egui_dock::{DockArea, DockState, TabViewer};
use egui_plot::{Line, Plot, PlotPoint, PlotPoints, Polygon};
use xcp_a2l::{Characteristic, Module, datatype_size};

#[cfg(feature = "desktop")]
use crate::host::load_module;
use crate::session::{Command, Session, simulator_module};

/// Limits of [`XcpApp::window_s`].
pub const MIN_WINDOW_S: f64 = 0.01;
pub const MAX_WINDOW_S: f64 = 600.0;

pub struct XcpApp {
    pub dock: DockState<Tab>,
    /// The sessions use the interfaces and files of this computer, so that
    /// there are some to choose from. False inside another program.
    pub on_host: bool,
    /// One connection per description file; never empty.
    pub sessions: Vec<Session>,
    /// Session shown in the Measure, Calibrate, DAQ and Log tabs.
    pub active: usize,
    /// Keep the plot's time axis on the newest samples.
    pub auto_scroll: bool,
    /// Seconds of history shown while auto scrolling.
    pub window_s: f64,
    /// Record DAQ samples to an MDF4 file.
    pub record: bool,
    /// Recording filename; {date}, {time}, {datetime} are substituted.
    pub record_file: String,
    /// Folder recordings are saved in; defaults to the working directory the
    /// client was started from.
    pub record_dir: String,
    /// `[stop] after_s` deadline: stop DAQ and recording then.
    pub stop_at: Option<Instant>,
    /// What a left-drag on the Measure plot does.
    pub zoom: ZoomMode,
    /// Plot coordinate where the current zoom drag began.
    pub zoom_from: Option<PlotPoint>,
    /// Fit the plot to the data on the next frame.
    pub reset_plot: bool,
    /// Time span the plot showed last frame; the axes autoscale over it.
    pub view_x: Option<(f64, f64)>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum ZoomMode {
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
pub enum Tab {
    Connect,
    Measure,
    Table,
    Calibrate,
    Daq,
    Flash,
    Log,
}

impl Tab {
    const ALL: [Tab; 7] = [
        Tab::Connect,
        Tab::Measure,
        Tab::Table,
        Tab::Calibrate,
        Tab::Daq,
        Tab::Flash,
        Tab::Log,
    ];

    pub fn title(&self) -> &'static str {
        match self {
            Tab::Connect => "Connect",
            Tab::Measure => "Measure",
            Tab::Table => "Table",
            Tab::Calibrate => "Calibrate",
            Tab::Daq => "DAQ",
            Tab::Flash => "Flash",
            Tab::Log => "Log",
        }
    }
}

pub struct Viewer<'a> {
    pub app: &'a mut XcpApp,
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
            Tab::Flash => crate::flash_ui::flash_ui(ui, self.app),
            Tab::Log => log_ui(ui, self.app),
        }
    }
}

impl XcpApp {
    pub fn cur(&self) -> &Session {
        &self.sessions[self.active]
    }

    /// The client with these connections, at least one.
    pub fn new(sessions: Vec<Session>, on_host: bool) -> Self {
        Self {
            dock: DockState::new(Tab::ALL.to_vec()),
            on_host,
            sessions,
            active: 0,
            auto_scroll: true,
            window_s: 1.0,
            record: false,
            record_file: "{date}_{time}_Demo.mf4".into(),
            record_dir: ".".into(),
            stop_at: None,
            zoom: ZoomMode::Box,
            zoom_from: None,
            reset_plot: false,
            view_x: None,
        }
    }

    /// Lets the sessions without a thread do their work.
    pub fn step(&mut self) {
        for s in &mut self.sessions {
            s.step();
        }
    }

    /// Draws the client into `ui`.
    pub fn show(&mut self, ui: &mut egui::Ui) {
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
            return;
        }
        self.active = self.active.min(self.sessions.len() - 1);
        toolbar(ui, self);
        status_bar(ui, self);
        let mut dock = std::mem::replace(&mut self.dock, DockState::new(Vec::new()));
        DockArea::new(&mut dock).show_inside(ui, &mut Viewer { app: self });
        self.dock = dock;
    }
}

#[cfg(feature = "desktop")]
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

/// Rows of the connect grid: which interface of this computer to use.
#[cfg(feature = "desktop")]
fn transport_ui(ui: &mut egui::Ui, s: &mut Session) {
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
            let devices = crate::host::list_devices(kind);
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
}

fn connect_ui(ui: &mut egui::Ui, app: &mut XcpApp) {
    #[cfg(feature = "desktop")]
    if app.on_host {
        session_list_ui(ui, app);
        ui.add_space(8.0);
    }
    let active = app.active;
    let s = &mut app.sessions[active];
    ui.strong(format!("Settings for {}", s.name()));
    egui::Grid::new("connect_grid")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .show(ui, |ui| {
            #[cfg(feature = "desktop")]
            if app.on_host {
                transport_ui(ui, s);
            }
            if !app.on_host {
                ui.label("Connection:");
                ui.weak(&s.target);
                ui.end_row();
            }

            if s.is_can() {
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
        if !app.on_host {
            return;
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
        // View: the time scale and how long samples are kept, both in seconds.
        ui.horizontal(|ui| {
            ui.checkbox(&mut app.auto_scroll, "Auto scroll");
            ui.add_enabled(
                app.auto_scroll,
                egui::DragValue::new(&mut app.window_s)
                    .range(MIN_WINDOW_S..=MAX_WINDOW_S)
                    .speed(0.05)
                    .max_decimals(3)
                    .suffix(" s"),
            )
            .on_hover_text("Time scale: seconds across the plot");
            ui.label("History");
            let mut keep = app.sessions[app.active].shared.lock().unwrap().history_s;
            if ui
                .add(
                    egui::DragValue::new(&mut keep)
                        .range(1.0..=3600.0)
                        .speed(1.0)
                        .suffix(" s"),
                )
                .on_hover_text("Seconds of samples kept per measurement")
                .changed()
            {
                for s in &app.sessions {
                    s.shared.lock().unwrap().history_s = keep;
                }
            }
            // The plot cannot show more than is kept.
            if app.window_s > keep {
                for s in &app.sessions {
                    s.shared.lock().unwrap().history_s = app.window_s;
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
        if !app.on_host {
            return;
        }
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

/// The points from time `x0` on, and the one before, where the line comes from.
fn since(pts: &[[f64; 2]], x0: f64) -> &[[f64; 2]] {
    &pts[pts.partition_point(|p| p[0] < x0).saturating_sub(1)..]
}

/// Plot every signal on the axes ticked for it. Each axis maps its own
/// autoscaled value range onto the plot's 0..1 height, so signals with
/// different scales share one time axis; an axis with no signal is hidden.
fn measure_plot(ui: &mut egui::Ui, app: &mut XcpApp, modules: &[(usize, Module)]) {
    let auto_scroll = app.auto_scroll;
    let window_s = app.window_s;
    // The newest sample of any plotted signal: the right edge while following.
    let latest = modules
        .iter()
        .flat_map(|(k, _)| {
            let s = &app.sessions[*k];
            let g = s.shared.lock().unwrap();
            let last = |(i, on): (usize, &[bool; 4])| {
                let t = g.samples.get(&i)?.last()?[0];
                on.contains(&true).then_some(t)
            };
            s.axes.iter().enumerate().filter_map(last).collect::<Vec<f64>>()
        })
        .reduce(f64::max);
    let follow = latest
        .filter(|_| auto_scroll)
        .map(|t| ((t - window_s).max(0.0), t.max(window_s)));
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
                    let pts = follow.map_or(&pts[..], |(x0, _)| since(pts, x0));
                    lines.push((a, format!("{stem}:{} [{short}]", m.name), pts.to_vec()));
                }
            }
        }
    }
    // Time span the axes autoscale over: the followed window, else last frame's view.
    let span = follow.or(app.view_x);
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

#[cfg(test)]
mod tests {
    use super::since;

    #[test]
    fn a_followed_window_starts_one_point_early() {
        let pts: Vec<[f64; 2]> = (0..10).map(|i| [f64::from(i), 0.0]).collect();
        assert_eq!(since(&pts, 7.5)[0][0], 7.0);
        assert_eq!(since(&pts, 0.0).len(), 10);
        assert_eq!(since(&pts, 99.0).len(), 1);
        assert!(since(&[], 1.0).is_empty());
    }
}

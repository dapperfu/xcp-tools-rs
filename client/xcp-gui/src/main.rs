//! egui front end for the command line tools: fill in a form, run the tool,
//! read its output. `xcp-gui [build folder]` opens on that folder.
//!
//! The tools are separate programs, so what runs here is what runs in a
//! terminal or a build script. `make gui` puts them inside this one; a build
//! without them looks beside this program and on `PATH`.

// No console window beside the GUI on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod bundle;
mod forms;
mod job;

use eframe::egui;
use forms::{A2lForm, ClientForm, DemoForm, TRANSPORTS};
use job::{Job, Mode, State, find_tool};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    A2l,
    Client,
    DemoC,
    DemoRust,
}

impl Tool {
    const ALL: [Tool; 4] = [Tool::A2l, Tool::Client, Tool::DemoC, Tool::DemoRust];

    fn program(self) -> &'static str {
        match self {
            Tool::A2l => "xcp-a2l",
            Tool::Client => "xcp-client",
            Tool::DemoC => "xcp_demo_c",
            Tool::DemoRust => "xcp-demo-rust",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Tool::A2l => "Generate A2L",
            Tool::Client => "Measure and calibrate",
            Tool::DemoC => "Demo server (C)",
            Tool::DemoRust => "Demo server (Rust)",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Tool::A2l => {
                "Write the A2L file of a firmware build from its ELF, map and symbol files."
            }
            Tool::Client => "Connect to an ECU, plot measurements and edit calibrations.",
            Tool::DemoC | Tool::DemoRust => {
                "A demo ECU on CAN and on TCP and UDP port 5555. On Windows, CAN goes \
                 through the vcan-rs gateway, which must be running."
            }
        }
    }

    fn missing(self) -> String {
        format!(
            "{} is not in this build of xcp-gui (make gui adds it), nor beside it or on PATH.",
            self.program()
        )
    }
}

struct App {
    tool: Tool,
    /// Where each of `Tool::ALL` is, looked up at startup.
    programs: [Option<PathBuf>; 4],
    a2l: A2lForm,
    client: ClientForm,
    demo: DemoForm,
    jobs: Vec<Job>,
    /// The job whose output is shown.
    shown: usize,
}

fn main() -> eframe::Result {
    let folder = std::env::args().nth(1);
    let mut app = App {
        tool: Tool::A2l,
        programs: Tool::ALL.map(|t| {
            let name = t.program();
            bundle::path(&format!("{name}{}", std::env::consts::EXE_SUFFIX))
                .or_else(|| find_tool(name))
        }),
        a2l: A2lForm::default(),
        client: ClientForm::default(),
        demo: DemoForm::default(),
        jobs: Vec::new(),
        shown: 0,
    };
    if let Some(folder) = folder {
        app.a2l.folder = folder;
        app.a2l.scan();
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900.0, 680.0])
            .with_min_inner_size([640.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native("XCP Tools", options, Box::new(|_cc| Ok(Box::new(app))))
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        for job in &mut self.jobs {
            job.poll();
        }
        if self.jobs.iter().any(Job::active) {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        egui::Panel::left("tools").resizable(false).show(ui, |ui| {
            ui.add_space(8.0);
            for (tool, program) in Tool::ALL.into_iter().zip(&self.programs) {
                let mut text = egui::RichText::new(tool.title());
                if program.is_none() {
                    text = text.weak();
                }
                ui.selectable_value(&mut self.tool, tool, text)
                    .on_hover_text(tool.program());
            }
        });
        egui::Panel::bottom("output")
            .resizable(true)
            .default_size(240.0)
            .show(ui, |ui| self.output_ui(ui));
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| self.tool_ui(ui));
        });
    }

    fn on_exit(&mut self) {
        for job in &mut self.jobs {
            job.close();
        }
    }
}

impl App {
    fn tool_ui(&mut self, ui: &mut egui::Ui) {
        let tool = self.tool;
        ui.heading(tool.title());
        ui.label(tool.about());
        ui.add_space(8.0);
        let (args, mode, label) = match tool {
            Tool::A2l => {
                a2l_ui(ui, &mut self.a2l);
                (self.a2l.args(), Mode::Console, "Generate")
            }
            Tool::Client => {
                client_ui(ui, &mut self.client);
                let mode = if self.client.headless {
                    Mode::Graceful
                } else {
                    Mode::Window
                };
                (self.client.args(), mode, "Start")
            }
            Tool::DemoC | Tool::DemoRust => {
                demo_ui(ui, &mut self.demo);
                (self.demo.args(), Mode::Console, "Start")
            }
        };
        ui.add_space(8.0);
        let index = Tool::ALL.iter().position(|t| *t == tool).unwrap_or(0);
        let Some(program) = self.programs[index].clone() else {
            ui.colored_label(ui.visuals().warn_fg_color, tool.missing());
            return;
        };
        let args = match args {
            Ok(args) => args,
            Err(need) => {
                ui.add_enabled(false, egui::Button::new(label));
                ui.weak(need);
                return;
            }
        };
        if ui.button(label).clicked() {
            self.run(tool, &program, &args, mode);
        }
        ui.add(
            egui::Label::new(
                egui::RichText::new(job::command_line(&program, &args))
                    .monospace()
                    .weak(),
            )
            .wrap(),
        );
    }

    fn run(&mut self, tool: Tool, program: &Path, args: &[String], mode: Mode) {
        let job =
            bundle::unpack(program).and_then(|()| Job::start(tool.program(), program, args, mode));
        match job {
            Ok(mut job) => {
                match tool {
                    Tool::A2l => job.a2l = Some(self.a2l.out.trim().to_string()),
                    Tool::Client => {}
                    // The bundled A2L fits the bundled server only.
                    Tool::DemoC | Tool::DemoRust => {
                        job.a2l = bundle::path(&format!("{}.a2l", tool.program()))
                            .filter(|a2l| bundle::unpack(a2l).is_ok())
                            .map(|a2l| a2l.display().to_string());
                        job.server = Some(self.demo.clone());
                    }
                }
                self.jobs.push(job);
            }
            Err(e) => {
                rfd::MessageDialog::new()
                    .set_level(rfd::MessageLevel::Error)
                    .set_title("XCP Tools")
                    .set_description(format!("Could not start {}: {e}", program.display()))
                    .show();
            }
        }
        self.shown = self.jobs.len().saturating_sub(1);
    }

    fn output_ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        let mut open = None;
        ui.horizontal_wrapped(|ui| {
            ui.strong("Output");
            for (k, job) in self.jobs.iter().enumerate() {
                let state = match job.state {
                    State::Running => "running",
                    State::Stopping => "stopping",
                    State::Done { ok: true } => "done",
                    State::Done { ok: false } => "failed",
                };
                ui.selectable_value(&mut self.shown, k, format!("{} ({state})", job.title));
            }
            if let Some(job) = self.jobs.get_mut(self.shown) {
                ui.separator();
                if job.active() {
                    let label = if job.state == State::Stopping {
                        "Force stop"
                    } else {
                        "Stop"
                    };
                    if ui.button(label).clicked() {
                        job.stop();
                    }
                }
                if ui.button("Copy").clicked() {
                    ui.ctx().copy_text(job.lines.join("\n"));
                }
                // A file is ready when its run has ended, a server while it runs.
                let ready = match job.server {
                    Some(_) => job.state == State::Running,
                    None => job.state == State::Done { ok: true },
                };
                if ready
                    && let Some(a2l) = &job.a2l
                    && ui.button("Use in client").clicked()
                {
                    open = Some((a2l.clone(), job.server.clone()));
                }
            }
            if self.jobs.iter().any(|j| !j.active()) && ui.button("Clear finished").clicked() {
                self.jobs.retain(Job::active);
                self.shown = self.jobs.len().saturating_sub(1);
            }
        });
        if let Some((a2l, server)) = open {
            if let Some(server) = server {
                self.client.use_server(&server, a2l);
            } else if !self.client.a2l.contains(&a2l) {
                self.client.a2l.push(a2l);
            }
            self.tool = Tool::Client;
        }
        ui.separator();
        let lines = self.jobs.get(self.shown).map_or(&[][..], |j| &j.lines);
        let height = ui.text_style_height(&egui::TextStyle::Monospace);
        egui::ScrollArea::both()
            .id_salt(self.shown)
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show_rows(ui, height, lines.len(), |ui, rows| {
                for line in &lines[rows] {
                    ui.add(egui::Label::new(egui::RichText::new(line).monospace()).extend());
                }
            });
    }
}

/// What the browse button of a file field opens.
#[derive(Clone, Copy)]
enum Pick {
    Open,
    Save,
    Folder,
}

/// A labelled path with a browse button. Returns whether it changed.
fn path_row(ui: &mut egui::Ui, label: &str, path: &mut String, pick: Pick, exts: &[&str]) -> bool {
    let name = ui.label(label);
    let mut changed = false;
    ui.horizontal(|ui| {
        if ui.button("Browse…").clicked() {
            let mut dialog = rfd::FileDialog::new();
            if !exts.is_empty() {
                dialog = dialog
                    .add_filter(label, exts)
                    .add_filter("All files", &["*"]);
            }
            let now = Path::new(path.trim());
            if let Some(dir) = now.ancestors().find(|d| d.is_dir()) {
                dialog = dialog.set_directory(dir);
            }
            let picked = match pick {
                Pick::Open => dialog.pick_file(),
                Pick::Folder => dialog.pick_folder(),
                Pick::Save => {
                    if let Some(file) = now.file_name() {
                        dialog = dialog.set_file_name(file.to_string_lossy());
                    }
                    dialog.save_file()
                }
            };
            if let Some(p) = picked {
                *path = p.display().to_string();
                changed = true;
            }
        }
        changed |= ui
            .add(egui::TextEdit::singleline(path).desired_width(f32::INFINITY))
            .labelled_by(name.id)
            .changed();
    });
    ui.end_row();
    changed
}

fn text_row(ui: &mut egui::Ui, label: &str, text: &mut String, hint: &str) {
    let name = ui.label(label);
    ui.add(egui::TextEdit::singleline(text).hint_text(hint))
        .labelled_by(name.id);
    ui.end_row();
}

fn grid(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, add);
}

fn a2l_ui(ui: &mut egui::Ui, form: &mut A2lForm) {
    grid(ui, "a2l_folder", |ui| {
        if path_row(ui, "Build folder", &mut form.folder, Pick::Folder, &[]) {
            form.scan();
        }
        if form.builds.len() > 1 {
            ui.label("Firmware");
            let name = |k: usize| {
                let file = form.builds[k].elf.file_name().unwrap_or_default();
                file.to_string_lossy().into_owned()
            };
            let mut chosen = form.build;
            egui::ComboBox::from_id_salt("a2l_build")
                .selected_text(name(chosen))
                .show_ui(ui, |ui| {
                    for k in 0..form.builds.len() {
                        ui.selectable_value(&mut chosen, k, name(k));
                    }
                });
            ui.end_row();
            if chosen != form.build {
                form.select(chosen);
            }
        }
    });
    match &form.problem {
        Some(problem) if !form.folder.trim().is_empty() => {
            ui.colored_label(ui.visuals().warn_fg_color, problem);
        }
        _ => {
            ui.weak("Files named like the ELF are filled in below. Only the ELF is required.");
        }
    }
    ui.add_space(8.0);
    grid(ui, "a2l_files", |ui| {
        path_row(ui, "ELF", &mut form.elf, Pick::Open, &["elf"]);
        path_row(ui, "Linker map", &mut form.map, Pick::Open, &["map"]);
        path_row(
            ui,
            "Symbols (nm -S)",
            &mut form.sym,
            Pick::Open,
            &["sym", "sys"],
        );
        path_row(ui, "Existing A2L", &mut form.a2l, Pick::Open, &["a2l"]);
        path_row(ui, "Write A2L to", &mut form.out, Pick::Save, &["a2l"]);
    });
    ui.checkbox(
        &mut form.all,
        "List every variable with debug info, not only annotated ones",
    );
}

fn client_ui(ui: &mut egui::Ui, form: &mut ClientForm) {
    grid(ui, "client", |ui| {
        ui.label("A2L files");
        ui.vertical(|ui| {
            let mut remove = None;
            for (k, path) in form.a2l.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.button("Remove").clicked() {
                        remove = Some(k);
                    }
                    ui.add(egui::Label::new(path).truncate());
                });
            }
            if let Some(k) = remove {
                form.a2l.remove(k);
            }
            if ui.button("Add…").clicked()
                && let Some(paths) = rfd::FileDialog::new()
                    .add_filter("A2L, map or symbols", &["a2l", "map", "sym"])
                    .add_filter("All files", &["*"])
                    .pick_files()
            {
                form.a2l
                    .extend(paths.iter().map(|p| p.display().to_string()));
            }
        });
        ui.end_row();
        path_row(ui, "Session file", &mut form.config, Pick::Open, &["toml"]);
        ui.label("Transport");
        egui::ComboBox::from_id_salt("transport")
            .selected_text(TRANSPORTS[form.transport].1)
            .show_ui(ui, |ui| {
                for (k, (_, title)) in TRANSPORTS.iter().enumerate() {
                    ui.selectable_value(&mut form.transport, k, *title);
                }
            });
        ui.end_row();
        let hint = match TRANSPORTS[form.transport].0 {
            "serial" if cfg!(windows) => "COM3",
            "serial" => "/dev/ttyUSB0",
            "socketcan" => "vcan0",
            _ => "127.0.0.1:5555",
        };
        text_row(ui, "Target", &mut form.target, hint);
        text_row(ui, "CAN id to ECU", &mut form.cto_id, "0x7E0");
        text_row(ui, "CAN id from ECU", &mut form.dto_id, "0x7E1");
        text_row(ui, "CONNECT mode", &mut form.mode, "0x00");
    });
    ui.checkbox(&mut form.extended, "29-bit CAN identifiers");
    ui.checkbox(&mut form.connect, "Connect at startup");
    ui.checkbox(
        &mut form.headless,
        "Run the session file without a window, output below",
    );
}

fn demo_ui(ui: &mut egui::Ui, form: &mut DemoForm) {
    grid(ui, "demo", |ui| {
        text_row(ui, "CAN interface", &mut form.interface, "vcan0");
        text_row(ui, "Command CAN id", &mut form.cmd_id, "0x7E0");
        text_row(ui, "Response CAN id", &mut form.res_id, "0x7E1");
    });
}

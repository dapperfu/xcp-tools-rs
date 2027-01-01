//! The Flash tab, for servers that offer flash programming.

use xcp_proto::pgm::{PgmInfo, Plan};

use crate::flash::{FlashState, describe, step_name};
use crate::session::Session;
use crate::ui::XcpApp;

pub(crate) fn flash_ui(ui: &mut egui::Ui, app: &mut XcpApp) {
    let on_host = app.on_host;
    let s = &mut app.sessions[app.active];
    ui.strong(format!("Flash {}", s.name()));
    let connected = s.connected();
    let (info, state) = {
        let g = s.shared.lock().unwrap();
        (g.flash.info.clone(), g.flash.state.clone())
    };
    // The result stays: the server disconnects when it restarts.
    state_ui(ui, s, &state);
    if matches!(state, FlashState::Running(_)) {
        return;
    }
    if !connected {
        ui.label("Connect to a server to flash it.");
        return;
    }
    let Some(info) = info else {
        ui.label("This server does not offer flash programming (PGM).");
        return;
    };
    ui.add_space(8.0);
    form_ui(ui, s, on_host);
    let plan = match &s.flash.image {
        None => None,
        Some(Err(e)) => Some(Err(e.clone())),
        Some(Ok(image)) => Some(Plan::new(&info, image)),
    };
    ui.add_space(8.0);
    match &plan {
        None => {}
        Some(Err(e)) => {
            ui.colored_label(egui::Color32::RED, e);
        }
        Some(Ok(plan)) => start_ui(ui, s, plan),
    }
    ui.separator();
    sectors_ui(ui, &info, plan.as_ref().and_then(|p| p.as_ref().ok()));
}

fn state_ui(ui: &mut egui::Ui, s: &Session, state: &FlashState) {
    match state {
        FlashState::Idle => {}
        FlashState::Running(progress) => {
            let (text, part) = match progress {
                None => ("Starting".into(), 0.0),
                Some(p) => (
                    format!("{} {} of {} bytes", step_name(p.step), p.done, p.total),
                    p.done as f32 / p.total.max(1) as f32,
                ),
            };
            ui.add(egui::ProgressBar::new(part).text(text));
            ui.label("Do not switch the server off.");
            if ui
                .button("Cancel")
                .on_hover_text("Stops after the current command and leaves the flash incomplete")
                .clicked()
            {
                s.shared.lock().unwrap().flash.cancel = true;
            }
        }
        FlashState::Done(text) => {
            ui.label(text);
            ui.weak("Load the A2L of the new firmware before connecting again.");
        }
        FlashState::Failed(text) => {
            ui.colored_label(egui::Color32::RED, text);
        }
        FlashState::NotConnected => {
            ui.colored_label(egui::Color32::RED, "Not flashed: not connected");
        }
    }
}

fn form_ui(ui: &mut egui::Ui, s: &mut Session, on_host: bool) {
    let form = &mut s.flash;
    let mut changed = false;
    if on_host {
        ui.horizontal(|ui| {
            ui.label("File:");
            let edit = egui::TextEdit::singleline(&mut form.path).desired_width(320.0);
            changed |= ui
                .add(edit)
                .on_hover_text("Intel HEX, S-record, ELF or binary")
                .changed();
            #[cfg(feature = "desktop")]
            if ui.button("Browse").clicked()
                && let Some(path) = rfd::FileDialog::new().pick_file()
            {
                form.path = path.display().to_string();
                changed = true;
            }
        });
        ui.horizontal(|ui| {
            ui.label("Address:");
            changed |= ui
                .add(egui::TextEdit::singleline(&mut form.address).desired_width(100.0))
                .on_hover_text("Where a binary file goes (decimal or 0x hex); the others know")
                .changed();
        });
    }
    ui.checkbox(&mut form.options.verify, "Read back and compare");
    ui.checkbox(&mut form.options.reset, "Restart the server afterwards");
    if changed {
        if form.path.is_empty() {
            form.image = None;
            form.confirm = false;
        } else {
            form.load();
        }
    }
}

fn start_ui(ui: &mut egui::Ui, s: &mut Session, plan: &Plan) {
    ui.label(describe(plan));
    if !s.flash.confirm {
        if ui.button("Flash…").clicked() {
            // It may have been built again since it was chosen.
            if !s.flash.path.is_empty() {
                s.flash.load();
            }
            s.flash.confirm = true;
        }
        return;
    }
    ui.horizontal(|ui| {
        ui.strong("Replace the program of the server?");
        if ui.button("Erase and program").clicked() {
            s.flash();
        }
        if ui.button("Back").clicked() {
            s.flash.confirm = false;
        }
    });
}

fn sectors_ui(ui: &mut egui::Ui, info: &PgmInfo, plan: Option<&Plan>) {
    if info.sectors.is_empty() {
        ui.weak(
            "The server does not name its flash sectors: exactly the range of the file is erased.",
        );
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("flash_sectors")
        .show(ui, |ui| {
            egui::Grid::new("flash_sector_table")
                .striped(true)
                .spacing([24.0, 4.0])
                .show(ui, |ui| {
                    for h in ["Sector", "Address", "Bytes", ""] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    for sector in &info.sectors {
                        ui.label(sector.number.to_string());
                        ui.monospace(format!("0x{:08X}", sector.address));
                        ui.monospace(sector.length.to_string());
                        let erased = plan
                            .is_some_and(|p| p.clear.contains(&(sector.address, sector.length)));
                        ui.label(if erased { "will be erased" } else { "" });
                        ui.end_row();
                    }
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{Command, simulator_module};
    use xcp_proto::mock::{FLASH_BASE, MockConfig, MockSlave, MockTransport};
    use xcp_proto::pgm::Block;

    struct Screen {
        ctx: egui::Context,
        app: XcpApp,
    }

    fn texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
        match shape {
            egui::Shape::Text(t) => {
                out.push((t.galley.text().into(), t.visual_bounding_rect().center()));
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
            _ => {}
        }
    }

    impl Screen {
        fn new(slave: fn(MockConfig) -> MockSlave) -> Self {
            let mut s = Session::in_step(Box::new(move |_, _, _| {
                Ok(Box::new(MockTransport::of(slave(MockConfig::default()))))
            }));
            let _ = s.tx.send(Command::Connect {
                kind: s.kind.clone(),
                target: s.target.clone(),
                module: Box::new(simulator_module()),
                opts: s.opts().unwrap(),
            });
            s.step();
            Self {
                ctx: egui::Context::default(),
                app: XcpApp::new(vec![s], false),
            }
        }

        /// Draws the tab: the texts on it and where they are.
        fn draw(&mut self, events: Vec<egui::Event>) -> Vec<(String, egui::Pos2)> {
            let size = egui::vec2(900.0, 700.0);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            };
            let app = &mut self.app;
            let mut output = self.ctx.run_ui(input, |ui| flash_ui(ui, app));
            // Nothing is painted.
            output.textures_delta.clear();
            let mut out = Vec::new();
            output.shapes.iter().for_each(|s| texts(&s.shape, &mut out));
            out
        }

        fn shows(&mut self, text: &str) -> bool {
            self.draw(Vec::new());
            self.draw(Vec::new()).iter().any(|(t, _)| t.contains(text))
        }

        fn click(&mut self, text: &str) {
            self.draw(Vec::new());
            let shown = self.draw(Vec::new());
            let (_, pos) = *shown.iter().find(|(t, _)| t == text).as_ref().unwrap();
            let pos = *pos;
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::default(),
            };
            self.draw(vec![egui::Event::PointerMoved(pos)]);
            self.draw(vec![button(true)]);
            self.draw(vec![button(false)]);
        }
    }

    #[test]
    fn a_server_without_flash_programming_has_no_button() {
        let mut screen = Screen::new(MockSlave::new);
        assert!(screen.shows("does not offer flash programming"));
        assert!(!screen.shows("Flash…"));
    }

    #[test]
    fn flashing_is_asked_about_first() {
        let mut screen = Screen::new(MockSlave::flashable);
        assert!(screen.shows("0x08000000") && !screen.shows("Flash…"));
        screen.app.sessions[0].flash.image = Some(Ok(vec![Block {
            address: FLASH_BASE,
            data: vec![1; 96],
        }]));
        assert!(screen.shows("4000 bytes in them are not in the file"));
        assert!(screen.shows("will be erased"));
        screen.click("Flash…");
        assert!(screen.app.sessions[0].shared.lock().unwrap().flash.state == FlashState::Idle);
        screen.click("Erase and program");
        assert!(screen.shows("Do not switch the server off."));
        screen.app.step();
        assert!(screen.shows("programmed and verified"));
        assert!(screen.shows("Connect to a server to flash it."));
    }
}

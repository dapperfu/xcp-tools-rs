//! egui XCP master: connect, plot measurements, edit calibrations, watch DAQ.

mod config;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui;
use xcp_client::flash::{FlashState, step_name};
use xcp_client::host::load_module;
use xcp_client::session::{Command, Session, parse_int, simulator_module};
use xcp_client::ui::XcpApp;

struct Window(XcpApp);

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.0.sessions.is_empty() {
            self.0.sessions.push(Session::new());
        }
        self.0.show(ui);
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
  --flash <file>    program this file (Intel HEX, S-record, ELF, .bin) into the
                    flash of the server; at once with --headless, otherwise it
                    is filled in on the Flash tab
  --flash-address <a>
                    where a .bin file goes
  --no-verify       do not read the flash back
  --no-reset        do not restart the server after flashing
These override the session file's [connection] and [flash] keys.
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
    let mut app = XcpApp::new(Vec::new(), true);
    if let Ok(dir) = std::env::current_dir() {
        app.record_dir = dir.display().to_string();
    }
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
        // The first server only: the others may be of another kind.
        if let (Some(f), 0) = (&cfg.flash, k) {
            s.flash.path = f.file.display().to_string();
            s.flash.address = f.address.as_ref().map(|a| a.text()).unwrap_or_default();
            s.flash.options.verify = f.verify;
            s.flash.options.reset = f.reset;
            s.flash.load();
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
    if headless && cfg.flash.is_some() {
        if let Err(e) = cfg.check_flash_only() {
            eprintln!("xcp-client: {e}");
            std::process::exit(2);
        }
        std::process::exit(flash_headless(&mut app.sessions[0]));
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
        Box::new(|_cc| Ok(Box::new(Window(app)))),
    )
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
    if let Some(file) = arg_value("--flash") {
        cfg.flash = Some(config::Flash {
            file,
            address: None,
            verify: true,
            reset: true,
        });
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let address = text("--flash-address");
    let has = |name: &str| args.iter().any(|a| a == name);
    match cfg.flash.as_mut() {
        Some(f) => {
            if let Some(t) = address {
                f.address = Some(config::IntOrText::Text(t));
            }
            f.verify &= !has("--no-verify");
            f.reset &= !has("--no-reset");
        }
        None if address.is_some() || has("--no-verify") || has("--no-reset") => {
            return Err("--flash-address, --no-verify and --no-reset need --flash".into());
        }
        None => {}
    }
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

/// Flash the server without a window. Returns the exit code.
fn flash_headless(s: &mut Session) -> i32 {
    if let Some(Err(e)) = &s.flash.image {
        eprintln!("xcp-client: {e}");
        return 2;
    }
    let opts = match s.opts() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("xcp-client: {e}");
            return 2;
        }
    };
    let quit = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        let _ = signal_hook::flag::register(sig, Arc::clone(&quit));
    }
    // Without a description: a boot loader has none of its variables.
    let mut module = simulator_module();
    module.measurements.clear();
    module.characteristics.clear();
    let _ = s.tx.send(Command::Connect {
        kind: s.kind.clone(),
        target: s.target.clone(),
        module: Box::new(module),
        opts,
    });
    s.flash();
    let mut printed = 0;
    let mut shown = None;
    let code = loop {
        thread::sleep(Duration::from_millis(50));
        let mut g = s.shared.lock().unwrap();
        for line in &g.log[printed.min(g.log.len())..] {
            println!("{line}");
        }
        printed = g.log.len();
        g.flash.cancel |= quit.load(Ordering::Relaxed);
        match &g.flash.state {
            FlashState::Running(Some(p)) => {
                let tenth = p.done * 10 / p.total.max(1);
                if shown != Some((p.step, tenth)) {
                    shown = Some((p.step, tenth));
                    println!("{} {}0 %", step_name(p.step), tenth);
                }
            }
            FlashState::Idle | FlashState::Running(None) => {}
            FlashState::Done(_) => break 0,
            FlashState::Failed(_) => break 3,
            FlashState::NotConnected => break 1,
        }
    };
    let _ = s.tx.send(Command::Disconnect);
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && s.shared.lock().unwrap().status != "disconnected" {
        thread::sleep(Duration::from_millis(20));
    }
    code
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

//! What the user filled in for each tool, and the arguments it becomes.

use std::path::Path;
use xcp_a2l::{BuildFiles, find_builds};

/// Add `flag value` unless the field was left empty.
fn option(args: &mut Vec<String>, flag: &str, value: &str) {
    let value = value.trim();
    if !value.is_empty() {
        args.extend([flag.to_string(), value.to_string()]);
    }
}

#[derive(Default)]
pub struct A2lForm {
    pub folder: String,
    /// Builds found in `folder`, one per ELF.
    pub builds: Vec<BuildFiles>,
    pub build: usize,
    /// Why the folder gave no build.
    pub problem: Option<String>,
    pub elf: String,
    pub map: String,
    pub sym: String,
    pub a2l: String,
    pub out: String,
    pub all: bool,
}

impl A2lForm {
    /// Scan `folder` and fill in the files of its first build.
    pub fn scan(&mut self) {
        self.builds.clear();
        self.problem = None;
        match find_builds(Path::new(self.folder.trim())) {
            Ok(builds) if builds.is_empty() => {
                self.problem = Some("No .elf file in this folder.".into());
            }
            Ok(builds) => self.builds = builds,
            Err(e) => self.problem = Some(e),
        }
        // On a problem this clears the files of the folder chosen before.
        self.select(0);
    }

    /// Fill in the files of one of the builds.
    pub fn select(&mut self, index: usize) {
        self.build = index;
        let text = |p: &Path| p.display().to_string();
        let b = self.builds.get(index);
        let optional = |p: Option<&std::path::PathBuf>| p.map_or(String::new(), |p| text(p));
        self.elf = optional(b.map(|b| &b.elf));
        self.map = optional(b.and_then(|b| b.map.as_ref()));
        self.sym = optional(b.and_then(|b| b.sym.as_ref()));
        self.a2l = optional(b.and_then(|b| b.a2l.as_ref()));
        self.out = optional(b.map(|b| &b.out));
    }

    pub fn args(&self) -> Result<Vec<String>, &'static str> {
        let mut args = Vec::new();
        option(&mut args, "--elf", &self.elf);
        option(&mut args, "--map", &self.map);
        option(&mut args, "--sym", &self.sym);
        option(&mut args, "--a2l", &self.a2l);
        if args.is_empty() {
            return Err("Choose a build folder or an ELF file.");
        }
        if self.out.trim().is_empty() {
            return Err("Choose where to write the A2L.");
        }
        option(&mut args, "--out", &self.out);
        if self.all {
            args.push("--all".into());
        }
        Ok(args)
    }
}

/// Transports of xcp-client: its argument and what the list shows.
pub const TRANSPORTS: [(&str, &str); 5] = [
    ("", "Default"),
    ("simulator", "Simulator"),
    ("tcp", "TCP"),
    ("serial", "Serial"),
    ("socketcan", "CAN (SocketCAN, vcan-rs)"),
];

#[derive(Default)]
pub struct ClientForm {
    pub a2l: Vec<String>,
    pub config: String,
    /// Index into `TRANSPORTS`.
    pub transport: usize,
    pub target: String,
    pub cto_id: String,
    pub dto_id: String,
    pub mode: String,
    pub extended: bool,
    pub connect: bool,
    pub headless: bool,
}

impl ClientForm {
    /// Connect to a demo server that was started with `server`.
    pub fn use_server(&mut self, server: &DemoForm, a2l: String) {
        self.a2l = vec![a2l];
        self.transport = TRANSPORTS
            .iter()
            .position(|(arg, _)| *arg == "socketcan")
            .unwrap_or(0);
        self.target = server.interface.trim().into();
        self.cto_id = server.cmd_id.trim().into();
        self.dto_id = server.res_id.trim().into();
        self.connect = true;
    }

    pub fn args(&self) -> Result<Vec<String>, &'static str> {
        if self.headless && self.config.trim().is_empty() {
            return Err("Running without a window needs a session file.");
        }
        let mut args = Vec::new();
        option(&mut args, "--config", &self.config);
        for path in &self.a2l {
            option(&mut args, "--a2l", path);
        }
        option(&mut args, "--transport", TRANSPORTS[self.transport].0);
        option(&mut args, "--target", &self.target);
        option(&mut args, "--cto-id", &self.cto_id);
        option(&mut args, "--dto-id", &self.dto_id);
        option(&mut args, "--mode", &self.mode);
        for (set, flag) in [
            (self.extended, "--extended"),
            (self.connect, "--connect"),
            (self.headless, "--headless"),
            (self.headless, "--stop-on-stdin-close"),
        ] {
            if set {
                args.push(flag.into());
            }
        }
        Ok(args)
    }
}

/// Both demo servers take the same positional arguments.
#[derive(Clone)]
pub struct DemoForm {
    pub interface: String,
    pub cmd_id: String,
    pub res_id: String,
}

impl Default for DemoForm {
    fn default() -> Self {
        DemoForm {
            interface: "vcan0".into(),
            cmd_id: "0x7E0".into(),
            res_id: "0x7E1".into(),
        }
    }
}

impl DemoForm {
    pub fn args(&self) -> Result<Vec<String>, &'static str> {
        let args = [&self.interface, &self.cmd_id, &self.res_id].map(|a| a.trim().to_string());
        if args.iter().any(String::is_empty) {
            return Err("The interface and both CAN ids are needed.");
        }
        Ok(args.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_demo_server_fills_in_the_client() {
        let mut form = ClientForm::default();
        form.use_server(&DemoForm::default(), "demo.a2l".into());
        let want = "--a2l demo.a2l --transport socketcan --target vcan0 --cto-id 0x7E0 \
                    --dto-id 0x7E1 --connect";
        assert_eq!(form.args().unwrap().join(" "), want);
    }

    #[test]
    fn a_build_folder_fills_in_the_a2l_run() {
        let dir = std::env::temp_dir().join(format!("xcp-gui-forms-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.elf", "a.map", "b.elf", "b.sym"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let path = |name: &str| dir.join(name).display().to_string();
        let mut form = A2lForm {
            folder: dir.display().to_string(),
            ..Default::default()
        };
        form.scan();
        let want = [
            "--elf",
            &path("a.elf"),
            "--map",
            &path("a.map"),
            "--out",
            &path("a.a2l"),
        ];
        assert_eq!(form.args().unwrap(), want);
        form.select(1);
        let want = [
            "--elf",
            &path("b.elf"),
            "--sym",
            &path("b.sym"),
            "--out",
            &path("b.a2l"),
        ];
        assert_eq!(form.args().unwrap(), want);

        // A bad folder must not leave the last one's files in place.
        form.folder = path("missing");
        form.scan();
        assert!(form.problem.is_some());
        assert!(form.args().is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn client_arguments_leave_empty_fields_out() {
        let mut form = ClientForm::default();
        assert!(form.args().unwrap().is_empty());
        form.a2l = vec!["one.a2l".into(), "two.a2l".into()];
        form.transport = 2;
        form.target = " 127.0.0.1:5555 ".into();
        form.connect = true;
        assert_eq!(
            form.args().unwrap().join(" "),
            "--a2l one.a2l --a2l two.a2l --transport tcp --target 127.0.0.1:5555 --connect"
        );
        form.headless = true;
        assert!(form.args().is_err());
    }
}

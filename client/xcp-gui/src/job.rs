//! Child processes of the GUI: find a tool, run it, collect what it prints.

use crate::forms::DemoForm;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

/// Output lines kept per job.
const MAX_LINES: usize = 5000;

/// The program `name`: beside this one, else on `PATH`.
pub fn find_tool(name: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let here = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let path = std::env::var_os("PATH").unwrap_or_default();
    here.into_iter()
        .chain(std::env::split_paths(&path))
        .map(|dir| dir.join(&file))
        .find(|p| p.is_file())
}

/// How a job is run and ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    /// Output is shown live; Stop and closing the GUI kill it.
    Console,
    /// As `Console`, but it is asked to finish by closing its standard input.
    Graceful,
    /// A program with its own window, which outlives the GUI. A pipe would
    /// break when the GUI closes, so its errors go to a file, shown at exit.
    Window,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Running,
    Stopping,
    Done { ok: bool },
}

pub struct Job {
    pub title: String,
    pub lines: Vec<String>,
    pub state: State,
    /// The A2L this run writes, or that describes the server it is; offered
    /// to the client.
    pub a2l: Option<String>,
    /// How to reach the server that this run is.
    pub server: Option<DemoForm>,
    mode: Mode,
    child: Child,
    stdin: Option<ChildStdin>,
    output: Receiver<String>,
    errors: Option<PathBuf>,
}

impl Job {
    pub fn start(title: &str, program: &Path, args: &[String], mode: Mode) -> io::Result<Job> {
        let mut command = Command::new(program);
        command.args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut errors = None;
        if mode == Mode::Window {
            let path = std::env::temp_dir().join(format!(
                "xcp-gui-{}-{}.log",
                std::process::id(),
                std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos())
            ));
            command.stdin(Stdio::null()).stdout(Stdio::null());
            command.stderr(File::create(&path)?);
            errors = Some(path);
        } else {
            command.stdin(if mode == Mode::Graceful {
                Stdio::piped()
            } else {
                Stdio::null()
            });
            command.stdout(Stdio::piped()).stderr(Stdio::piped());
        }
        let mut child = command.spawn()?;
        let (tx, output) = channel();
        if let Some(out) = child.stdout.take() {
            forward(out, tx.clone());
        }
        if let Some(err) = child.stderr.take() {
            forward(err, tx);
        }
        Ok(Job {
            title: title.into(),
            lines: vec![format!("> {}", command_line(program, args))],
            state: State::Running,
            a2l: None,
            server: None,
            mode,
            stdin: child.stdin.take(),
            child,
            output,
            errors,
        })
    }

    pub fn active(&self) -> bool {
        !matches!(self.state, State::Done { .. })
    }

    /// Collect new output and notice the end of the process.
    pub fn poll(&mut self) {
        if !self.active() {
            return;
        }
        // Ask for the status first: lines read after an exit are the last ones.
        let status = self.child.try_wait();
        if let Ok(None) = status {
            self.lines.extend(self.output.try_iter());
        } else {
            // The readers end with the process; a grandchild that keeps the
            // pipe open must not hang the window.
            let deadline = Instant::now() + Duration::from_millis(500);
            while let Ok(line) = self
                .output
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                self.lines.push(line);
            }
            if let Some(path) = self.errors.take() {
                let text = std::fs::read(&path).unwrap_or_default();
                let text = String::from_utf8_lossy(&text);
                self.lines.extend(text.lines().map(String::from));
                let _ = std::fs::remove_file(path);
            }
            let (ok, end) = match status {
                Ok(Some(s)) => (s.success(), s.to_string()),
                Ok(None) => unreachable!(),
                Err(e) => (false, e.to_string()),
            };
            self.lines.push(if self.state == State::Stopping {
                format!("[stopped, {end}]")
            } else {
                format!("[finished, {end}]")
            });
            self.state = State::Done { ok };
        }
        if self.lines.len() > MAX_LINES {
            self.lines.drain(..self.lines.len() - MAX_LINES);
        }
    }

    /// End the process. A graceful job gets to finish; a second call kills it.
    pub fn stop(&mut self) {
        if self.stdin.take().is_none() {
            let _ = self.child.kill();
        }
        self.state = State::Stopping;
    }

    /// End what must not outlive the GUI, giving a recording time to close.
    pub fn close(&mut self) {
        if !self.active() || self.mode == Mode::Window {
            return;
        }
        self.stop();
        let deadline = Instant::now() + Duration::from_secs(7);
        while self.active() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
            self.poll();
        }
        if self.active() {
            let _ = self.child.kill();
        }
    }
}

/// Send each line of a pipe, whatever its encoding, until the pipe closes.
fn forward(pipe: impl Read + Send + 'static, tx: Sender<String>) {
    thread::spawn(move || {
        let mut pipe = BufReader::new(pipe);
        let mut line = Vec::new();
        while pipe.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            let text = String::from_utf8_lossy(&line);
            if tx.send(text.trim_end().to_string()).is_err() {
                break;
            }
            line.clear();
        }
    });
}

/// The command as it would be typed, to show and to copy.
pub fn command_line(program: &Path, args: &[String]) -> String {
    let name = program.file_stem().unwrap_or_default().to_string_lossy();
    let mut out = name.into_owned();
    for arg in args {
        out.push(' ');
        if arg.is_empty() || arg.contains(char::is_whitespace) {
            out.push_str(&format!("\"{arg}\""));
        } else {
            out.push_str(arg);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finish(job: &mut Job) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while job.active() {
            assert!(Instant::now() < deadline, "job did not end");
            thread::sleep(Duration::from_millis(10));
            job.poll();
        }
    }

    #[test]
    fn quotes_only_what_needs_it() {
        let args = ["--elf".to_string(), "C:/my build/app.elf".to_string()];
        assert_eq!(
            command_line(Path::new("bin/xcp-a2l"), &args),
            "xcp-a2l --elf \"C:/my build/app.elf\""
        );
    }

    #[test]
    fn collects_output_and_exit_status() {
        let rustc = find_tool("rustc").expect("rustc on PATH");
        let mut job = Job::start("t", &rustc, &["--version".into()], Mode::Console).unwrap();
        finish(&mut job);
        assert_eq!(job.state, State::Done { ok: true });
        assert!(job.lines[1].starts_with("rustc "), "{:?}", job.lines);

        for mode in [Mode::Console, Mode::Window] {
            let mut job = Job::start("t", &rustc, &["--no-such-flag".into()], mode).unwrap();
            finish(&mut job);
            assert_eq!(job.state, State::Done { ok: false });
            assert!(job.lines.iter().any(|l| l.contains("no-such-flag")));
            assert!(job.lines.len() > 2, "{mode:?}: {:?}", job.lines);
        }
    }

    #[test]
    fn a_graceful_job_ends_when_its_input_closes() {
        // `rustc -` compiles its standard input, so it waits for the end of it.
        let rustc = find_tool("rustc").expect("rustc on PATH");
        let args = ["--crate-type=lib", "--emit=dep-info=-", "-"].map(String::from);
        let mut job = Job::start("t", &rustc, &args, Mode::Graceful).unwrap();
        thread::sleep(Duration::from_millis(200));
        job.poll();
        assert_eq!(job.state, State::Running);
        job.stop();
        assert_eq!(job.state, State::Stopping);
        finish(&mut job);
        assert_eq!(job.state, State::Done { ok: true }, "{:?}", job.lines);
    }
}

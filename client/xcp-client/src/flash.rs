//! Flashing a server: what is to be flashed, how far it is, and the work in
//! the session's worker. The protocol is in [`xcp_proto::pgm`].

use std::path::Path;
use std::sync::Mutex;

use xcp_proto::XcpMaster;
use xcp_proto::pgm::{self, Block, Options, PgmInfo, Plan, Progress, Step};

use crate::session::{Command, Session, Shared, parse_int};

/// What the Flash tab has been told.
#[derive(Clone, Debug, Default)]
pub struct FlashForm {
    pub path: String,
    /// Where a binary file goes. The other formats have addresses.
    pub address: String,
    pub options: Options,
    /// The file, once read.
    pub image: Option<Result<Vec<Block>, String>>,
    /// The user is being asked whether to go ahead.
    pub confirm: bool,
}

impl FlashForm {
    /// Reads the file.
    pub fn load(&mut self) {
        self.confirm = false;
        self.image = Some(self.read());
    }

    fn read(&self) -> Result<Vec<Block>, String> {
        let address = match self.address.trim() {
            "" => None,
            text => Some(parse_int(text).ok_or(format!("address {text:?}: not a number"))?),
        };
        let data = std::fs::read(&self.path).map_err(|e| format!("{}: {e}", self.path))?;
        crate::image::parse(&self.path, &data, address)
    }

    fn name(&self) -> String {
        Path::new(&self.path)
            .file_name()
            .map_or_else(|| "image".into(), |n| n.to_string_lossy().into_owned())
    }
}

/// An image on its way to the worker.
pub struct FlashJob {
    pub name: String,
    pub image: Vec<Block>,
    pub options: Options,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum FlashState {
    #[default]
    Idle,
    /// None until the worker has begun.
    Running(Option<Progress>),
    Done(String),
    Failed(String),
    /// There was no server to flash.
    NotConnected,
}

/// The part of [`Shared`] about flashing.
#[derive(Default)]
pub struct Flashing {
    /// The flash of the connected server. None when it cannot be flashed.
    pub info: Option<PgmInfo>,
    pub state: FlashState,
    /// Set to end the run that is under way.
    pub cancel: bool,
}

impl Flashing {
    pub fn running(&self) -> bool {
        matches!(self.state, FlashState::Running(_))
    }
}

pub fn step_name(step: Step) -> &'static str {
    match step {
        Step::Erase => "Erasing",
        Step::Program => "Programming",
        Step::Verify => "Verifying",
    }
}

/// "12 KiB in 3 range(s) are programmed ...", for the question before it.
pub fn describe(plan: &Plan) -> String {
    let mut text = format!(
        "Erases {} bytes in {} range(s) and programs {} bytes.",
        plan.clear_size(),
        plan.clear.len(),
        plan.program_size()
    );
    let lost = plan.clear_size().saturating_sub(plan.program_size());
    if lost > 0 {
        text += &format!(
            " Sectors are erased whole: {lost} bytes in them are not in the file and will be empty."
        );
    }
    text
}

impl Session {
    /// Sends the image of the form to the worker.
    pub fn flash(&mut self) {
        self.flash.confirm = false;
        let Some(Ok(image)) = self.flash.image.clone() else {
            return;
        };
        {
            let mut g = self.shared.lock().unwrap();
            g.flash.cancel = false;
            g.flash.state = FlashState::Running(None);
        }
        let _ = self.tx.send(Command::Flash(FlashJob {
            name: self.flash.name(),
            image,
            options: self.flash.options,
        }));
    }
}

/// After CONNECT: the flash of a server that has some to program.
pub(crate) fn read_info(m: &mut XcpMaster) -> Option<PgmInfo> {
    m.info
        .supports_pgm()
        .then(|| m.get_pgm_info().unwrap_or_default())
}

/// Flashes in the worker. True when the server has restarted, so that the
/// connection is over.
pub(crate) fn run(m: Option<&mut XcpMaster>, job: &FlashJob, shared: &Mutex<Shared>) -> bool {
    let Some(m) = m.filter(|m| m.is_connected()) else {
        let mut g = shared.lock().unwrap();
        g.flash.state = FlashState::NotConnected;
        g.log("flash: not connected".into());
        return false;
    };
    let name = &job.name;
    shared.lock().unwrap().log(format!("flash: {name} started"));
    let result = pgm::flash(m, &job.image, job.options, &mut |p| {
        let mut g = shared.lock().unwrap();
        g.flash.state = FlashState::Running(Some(p));
        !g.flash.cancel
    });
    let state = match result {
        Ok(outcome) => {
            let checked = match (outcome.verified, outcome.unreadable) {
                (true, _) => "programmed and verified".into(),
                (_, Some(why)) => {
                    format!("programmed, but NOT verified: the flash cannot be read ({why})")
                }
                _ => "programmed, not verified".into(),
            };
            let end = if job.options.reset {
                "; the server restarts"
            } else {
                "; the server was not restarted"
            };
            FlashState::Done(format!("{name} {checked}{end}"))
        }
        Err(e) => FlashState::Failed(format!("{name}: {e}")),
    };
    let mut g = shared.lock().unwrap();
    match &state {
        FlashState::Done(text) => g.log(format!("flash: {text}")),
        FlashState::Failed(text) => g.log(format!("flash failed: {text}")),
        _ => {}
    }
    g.flash.state = state;
    !m.is_connected()
}

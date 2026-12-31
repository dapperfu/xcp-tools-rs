//! Without the `desktop` feature there is no file to record to.

use std::sync::Mutex;

use xcp_a2l::Module;

use crate::session::Shared;

#[derive(Default)]
pub struct Recorder {
    pub writer: Option<()>,
}

impl Recorder {
    pub fn start(&mut self, _: &str, _: &Module, _: &[usize], shared: &Mutex<Shared>) {
        shared
            .lock()
            .unwrap()
            .log("recording is not available here".into());
    }
    pub fn write(&mut self, _: usize, _: f64, _: f64, _: &mut Shared) {}
    pub fn stop(&mut self, _: &Mutex<Shared>) {}
}

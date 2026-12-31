//! Recording of the DAQ samples to an MDF file.

use std::collections::HashMap;
use std::sync::Mutex;

use xcp_a2l::Module;

use crate::mdf;
use crate::session::Shared;

/// The open MDF recording and the measurement id -> channel group map.
#[derive(Default)]
pub struct Recorder {
    pub writer: Option<mdf::MdfWriter>,
    pub index: HashMap<usize, usize>,
    /// Plot time of the first recorded sample; MDF time is relative to it.
    pub t_start: Option<f64>,
}

impl Recorder {
    pub fn start(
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

    pub fn write(&mut self, id: usize, t: f64, v: f64, g: &mut Shared) {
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

    pub fn stop(&mut self, shared: &Mutex<Shared>) {
        let Some(w) = self.writer.take() else { return };
        let mut g = shared.lock().unwrap();
        let file = g.recording.take().unwrap_or_default();
        match w.finish() {
            Ok(n) => g.log(format!("recorded {n} samples to {file}")),
            Err(e) => g.log(format!("record {file}: {e}")),
        }
    }
}

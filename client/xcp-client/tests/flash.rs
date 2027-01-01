//! Flashing through a session, as the Flash tab does it.

use xcp_client::flash::FlashState;
use xcp_client::session::{Command, Session, simulator_module};
use xcp_proto::mock::{FLASH_BASE, MockConfig, MockSlave, MockTransport};
use xcp_proto::pgm::Block;

fn session(flashable: bool) -> Session {
    Session::in_step(Box::new(move |_, _, _| {
        let cfg = MockConfig::default();
        let slave = if flashable {
            MockSlave::flashable(cfg)
        } else {
            MockSlave::new(cfg)
        };
        Ok(Box::new(MockTransport::of(slave)))
    }))
}

fn connect(s: &mut Session) {
    let opts = s.opts().unwrap();
    let _ = s.tx.send(Command::Connect {
        kind: s.kind.clone(),
        target: s.target.clone(),
        module: Box::new(simulator_module()),
        opts,
    });
    s.step();
}

fn flash(s: &mut Session, address: u32) -> FlashState {
    let data = vec![0x5A; 300];
    s.flash.image = Some(Ok(vec![Block { address, data }]));
    s.flash();
    s.step();
    s.shared.lock().unwrap().flash.state.clone()
}

#[test]
fn a_running_measurement_is_stopped_and_the_server_flashed() {
    let mut s = session(true);
    connect(&mut s);
    let sectors = |s: &Session| {
        let g = s.shared.lock().unwrap();
        g.flash.info.as_ref().map(|i| i.sectors.len())
    };
    assert_eq!(sectors(&s), Some(16));
    let _ = s.tx.send(Command::Start { selected: vec![0] });
    s.step();
    assert!(s.shared.lock().unwrap().daq_running);

    let state = flash(&mut s, FLASH_BASE);
    assert!(
        matches!(&state, FlashState::Done(t) if t.contains("programmed and verified")),
        "{state:?}"
    );
    assert!(!s.shared.lock().unwrap().daq_running);
    assert!(!s.connected(), "the server has restarted");
    connect(&mut s);
    assert!(s.connected());
}

#[test]
fn what_cannot_be_flashed_is_said() {
    let mut s = session(true);
    assert_eq!(flash(&mut s, FLASH_BASE), FlashState::NotConnected);
    connect(&mut s);
    assert!(matches!(flash(&mut s, 0x100), FlashState::Failed(_)));
    assert!(s.connected());

    let mut s = session(false);
    connect(&mut s);
    assert!(s.shared.lock().unwrap().flash.info.is_none());
    assert!(matches!(flash(&mut s, FLASH_BASE), FlashState::Failed(_)));
}

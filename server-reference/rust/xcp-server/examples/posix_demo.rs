//! XCP demo ECU for Linux and Windows: TCP and UDP on port 5555, or the port given as
//! the first argument. The Rust counterpart of
//! `server-reference/c/examples/posix_demo/main.c`, with the same variables, so the C
//! server's host test and the desktop client work with either.
//!
//! Measurement:  demo_counter (u32), demo_sine (f32)
//! Calibration:  demo_gain (f32), demo_enable (u8)
//! Events:       0 = 10 ms, 1 = 100 ms
//!
//! ```text
//! cargo run --release --example posix_demo --features std -- 5555
//! ```

use std::time::{Duration, Instant};

use xcp_server::net::{Ethernet, MonotonicClock, fine_timer};
use xcp_server::{Address, Config, Event, Memory, Server, Unit, calibration, measurement, symbols};

static EV_10MS: Event = Event::new(c"10ms", 10, Unit::Ms1);
static EV_100MS: Event = Event::new(c"100ms", 100, Unit::Ms1);
static EVENTS: [&Event; 2] = [&EV_10MS, &EV_100MS];

#[measurement(event = EV_10MS)]
static demo_counter: u32 = 0;
#[measurement(event = EV_10MS)]
static demo_sine: f32 = 0.0;
#[calibration]
static demo_gain: f32 = 1.0;
#[calibration]
static demo_enable: u8 = 1;

/// The memory of the program image: the master may read all of it and write
/// its data, so a wrong address gets an error response instead of a crash.
struct Image;

#[cfg(not(windows))]
unsafe extern "C" {
    // Defined by the linker.
    static __executable_start: u8;
    static etext: u8;
    static end: u8;
}

#[cfg(windows)]
unsafe extern "C" {
    // The headers of the image, from the linker too.
    static __ImageBase: u8;
}

/// On Windows the image has its section table: all of the image is readable,
/// and what the table calls writable may be written.
#[cfg(windows)]
impl Image {
    fn allowed(at: Address, len: u32, write: bool) -> bool {
        const MEM_WRITE: u32 = 0x8000_0000;
        let base = &raw const __ImageBase;
        // SAFETY: the offsets are those of the PE format, and the headers
        // stay mapped with the image.
        let u32_at = |offset: usize| unsafe { base.add(offset).cast::<u32>().read_unaligned() };
        let nt = u32_at(0x3C) as usize;
        let sections = (u32_at(nt + 4) >> 16) as usize;
        let table = nt + 24 + (u32_at(nt + 20) & 0xFFFF) as usize;
        let within = |start: u32, size: u32| {
            (at.address as usize)
                .checked_sub(base as usize + start as usize)
                .is_some_and(|a| a <= size as usize && len as usize <= size as usize - a)
        };
        if !write {
            return within(0, u32_at(nt + 24 + 56));
        }
        (0..sections)
            .map(|k| table + 40 * k)
            .any(|s| u32_at(s + 36) & MEM_WRITE != 0 && within(u32_at(s + 12), u32_at(s + 8)))
    }
}

#[cfg(not(windows))]
impl Image {
    fn allowed(at: Address, len: u32, write: bool) -> bool {
        // Only the addresses of the linker's symbols are taken.
        let start = (&raw const __executable_start) as usize;
        let text_end = (&raw const etext) as usize;
        let image_end = (&raw const end) as usize;
        let a = at.address as usize;
        let lo = if write { text_end } else { start };
        a >= lo && a <= image_end && len as usize <= image_end - a
    }
}

// SAFETY: the image is mapped; its data is written only through volatile
// accesses of the annotated variables.
unsafe impl Memory for Image {
    fn read_allowed(&self, at: Address, len: u32) -> bool {
        Self::allowed(at, len, false)
    }

    fn write_allowed(&self, at: Address, len: u32) -> bool {
        Self::allowed(at, len, true)
    }
}

/// Packets and DAQ pool of the C demo's `xcp_cfg.h`.
type DemoServer = Server<Image, MonotonicClock, 248, 1400, 16, 64, 1024>;

fn main() -> std::io::Result<()> {
    if std::env::args().skip(1).any(|a| a == "-h" || a == "--help") {
        println!(
            "Usage: posix_demo [port]

Arguments:
  port         TCP/UDP port to listen on (default: 5555)

Options:
  -h, --help   show this help"
        );
        return Ok(());
    }
    let port = std::env::args()
        .nth(1)
        .and_then(|p| p.parse().ok())
        .unwrap_or(5555);
    let config = Config::new("xcp_demo").events(&EVENTS);
    let mut server = Box::new(DemoServer::new(config, Image, MonotonicClock));
    fine_timer();
    let mut eth = Ethernet::bind(port)?;
    let (ev_10ms, ev_100ms) = (server.event_id(&EV_10MS), server.event_id(&EV_100MS));

    println!("xcp_demo listening on TCP+UDP port {port}");
    for s in symbols() {
        println!("  {:<12} @ {:p}", s.name().to_string_lossy(), s.address());
    }

    let period = Duration::from_millis(10);
    let mut next = Instant::now() + period;
    let mut tick: u32 = 0;
    loop {
        let now = Instant::now();
        if now < next {
            eth.poll(&mut *server, next - now)?;
            continue;
        }
        next += period;
        tick = tick.wrapping_add(1);
        if demo_enable.get() != 0 {
            demo_counter.update(|c| c.wrapping_add(1));
            demo_sine
                .set(demo_gain.get() * (std::f32::consts::TAU * (tick % 100) as f32 / 100.0).sin());
        }
        server.event(ev_10ms, eth.sender());
        if tick % 10 == 0 {
            server.event(ev_100ms, eth.sender());
        }
        eth.poll(&mut *server, Duration::ZERO)?;
    }
}

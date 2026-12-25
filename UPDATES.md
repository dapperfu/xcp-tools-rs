# Updates

This file is a back-ported history of xcp-tooling. The version tags were
applied after the fact from git history: each reconstructed minor marks the
biggest feature that landed in that window. Dates are author dates.

The crates stayed at `0.1.0` until the published **0.2.0** release on
2026-12-24. That real crate bump is tag `v0.2.0` on `f54abec`. Reconstructed
**0.2.0** below is the earlier Debian-package milestone (`d1e98be`); it has
no git tag, because `v0.2.0` already names the published release.

Crate, Python, and Arduino library version numbers were not rewritten to
match this reconstructed series.

## 0.10.0 — 2026-12-24

Tag: `v0.10.0` (`43f1382`)

Headless `xcp-client` can read named A2L measurements or raw addresses after
connect, and the project logos are on the README and docs index.

- `beba2a1` Add a `[[read]]` table that names an A2L measurement or an address and size for headless reads
- `aa0670c` Log GET_STATUS in headless mode and print each `[[read]]` name or address after connect
- `276cbd4` Document the `[[read]]` table and GET_STATUS logging in the session-file notes
- `175086f` … `43f1382` Add the project logos and link them from the README and `docs/index.html`

## Published 0.2.0 — 2026-12-24

Tag: `v0.2.0` (`f54abec`)

This is the published crate release. Every client crate, the Rust server
workspace, and the Python package moved from `0.1.0` to `0.2.0`. It is not
the same event as reconstructed 0.2.0 (the first Debian package, below).

- `cb8c1ab` Name the `.deb` `xcp-tools-<tag>-<date><time>.<commit>[+dirty].deb`
- `f54abec` Bump every crate, workspace dependency, and the Python package to 0.2.0

## 0.9.0 — 2026-12-24

Tag: `v0.9.0` (`2816a3a`)

The Measure plot draws signals on four autoscaled Y axes from a channel
table, so traces with different units can share one view.

- `0111473` Preset the transport and CAN network from the command line or session file
- `2816a3a` Plot measure signals on four autoscaled Y axes from a channel table

## 0.8.0 — 2026-12-24

Tag: `v0.8.0` (`1161dbe`)

`xcp-a2l` reads the XCP transport record from the ELF and writes
`XCP_ON_CAN`, `XCP_ON_SCI`, and `PROTOCOL_LAYER` into the A2L.

- `4335253` Read the XCP transport record from the ELF and write `XCP_ON_CAN`, `XCP_ON_SCI` and `PROTOCOL_LAYER`
- `1161dbe` Test the transport record reader on host and PowerPC objects and read the record from its own section

## 0.7.0 — 2026-12-23

Tag: `v0.7.0` (`fe4b167`)

`xcp-client` can connect to several servers at once, show every A2L's
signals with file prefixes, and edit values in a table.

- `62a6983` Install the `.deb` under `/opt/xcp-tools`
- `c590d4c` Let the master send CONNECT with any mode byte
- `8c71058` Rename the `.deb` package to `xcp-tools`
- `38cb2ef` Connect to several servers at once from the client GUI
- `6da81e2` Drop the per-server A2L button and poll only selected signals
- `fe4b167` Show every A2L's signals with file prefixes and add a value table

## 0.6.0 — 2026-12-23

Tag: `v0.6.0` (`fc7dbd5`)

Python bindings (`xcp_tools`) wrap the Rust master: connect, read, write,
and measure by A2L name, with LED_Blink examples and SIL tests in QEMU.

- `07cf059` Add the PyO3 extension crate for the XCP master
- `5e5a992` Add the `xcp_tools` package entry point
- `7f36d7e` Add the A2L datatype codec
- `a603651` Add Session: read, write and measure by A2L name
- `171e0d7` Add SilBoard to run a DEVKIT-MPC5744P image in QEMU with the SIL harness
- `a1987d1` … `6624199` Add the LED_Blink Python examples
- `066b4c1` Add offline tests of the Python bindings
- `0381aff` Add SIL tests against LED_Blink_XCP_MPC5744P in QEMU
- `fc7dbd5` Add the README of the Python bindings

## 0.5.0 — 2026-12-18

Tag: `v0.5.0` (`430b993`)

Matching `server-c` and `server-rust` demo ECUs serve the same waveforms
and counters on SocketCAN and on TCP/UDP port 5555.

- `91bf0c2` Add `server-c`, the C demo server matching `server-rust`
- `7adffbc` Add `make run-demo-c` and `make run-demo-rust`
- `124c855` Add phase and the two counters to `server-rust`
- `9623a71` Serve `server-rust` over TCP/UDP `0.0.0.0:5555` as well as CAN
- `9a37e0a` Serve `server-c` over TCP/UDP `0.0.0.0:5555` as well as CAN
- `430b993` Document TCP/UDP on the demo servers
- `f343f64` Add a save folder to the `xcp-client` record area
- `ffff5dc` Add a top toolbar with box, time-only and value-only zoom
- `9aa92ed` Add an XCP and xcp-tooling overview page in `docs/`
- `f561558` Bundle the demo servers in the `.deb`
- `4ed2bec` Scan a directory for firmware inputs in `xcp-a2l`
- `23d02d0` Add `make deb-rpi` to cross-build the `.deb` for a Raspberry Pi

## 0.4.0 — 2026-12-18

Tag: `v0.4.0` (`9af15e3`)

`xcp-client` loads TOML session files and can run headless: connect,
record, and exit without the GUI. SIGINT, SIGTERM, and SIGHUP stop a
headless run cleanly.

- `0398ec4` Move the C and Rust servers into `server-reference`
- `c0ab563` Add a demo server with tunable waveforms and `make run-demo`
- `777c658` Add TOML session files and headless mode to `xcp-client`
- `1cb8cd3` … `d4567fa` Add the session-file examples and their README
- `e11d109` Handle SIGINT/SIGTERM/SIGHUP in headless `xcp-client`
- `9af15e3` Document headless signal handling for `xcp-client`

## 0.3.0 — 2026-12-18

Tag: `v0.3.0` (`8883f20`)

`xcp-client` records DAQ samples to MDF 4 files. The same window also
made the client easier to start: device lists, `--a2l`, plot scrolling,
and `--help` on the tools.

- `612d5ab` List devices for the selected transport
- `122461c` Accept an A2L path on the `xcp-client` command line
- `d8c6909` Add a SocketCAN signals server with three LEDs
- `07a714d` Auto scroll the Measure plot to the current time
- `67c6ea9` Make the Measure sample limit configurable
- `bffe14c` Toggle the DAQ button between start and stop
- `6c48758` … `e40795a` Add `--help` / `-h` to the command-line tools
- `3f7af85` Lay out the `xcp-client` Connect tab as a form with a status bar
- `8883f20` Record DAQ samples to MDF 4 files from `xcp-client`

## 0.2.0 — 2026-12-05

No tag. Documented here only; published `v0.2.0` is the later crate release.

First Debian package of the host tools (`make deb`). In the same window the
Rust server and the client master moved onto the typed packets of `xcp-wire`.

- `76452ec` Add typed commands and responses to `xcp-wire`
- `93401f5` Run the core on the typed packets of `xcp-wire`
- `c0a9ed9` Move `xcp-proto` to the packets of `xcp-wire`
- `ef7b32e` Test the master against the C and the Rust demo ECU
- `db75929` Package the host tools as a Debian package
- `d1e98be` Document the host-tool Debian package

## 0.1.0 — 2026-12-05

Tag: `v0.1.0` (`170c4d1`)

A `no_std` Rust XCP server (`xcp-server`, `xcp-wire`, `xcp-server-macros`)
joins the C drop-in. The repository also gained a README and a top-level
Makefile (`make build`, `make test`, `make demo`, `make run`).

- `b50756d` Add a README with what the repository holds and why
- `73e3883` Add a top-level Makefile for build and housekeeping tasks
- `92f67ec` Add the XCP server in Rust
- `c126926` Test the Rust XCP core against the C core
- `7edfcd9` Build and test the Rust server from the Makefile
- `170c4d1` List the Rust server in the README

## 0.0.1 — 2026-12-04

Tag: `v0.0.1` (`f1a8795`)

First working build: portable C99 XCP slave, `xcp-client`, and `xcp-a2l`
writing an A2L from the ELF and map that matches the running image.

- `7495371` Add the drop-in XCP slave API and SocketCAN
- `221306a` Add the egui master and A2L generator
- `83631c3` Recognize the full standard XCP command set
- `0644b39` Stub the same standard commands on the master
- `eb7aa1e` Generate an accurate A2L from the ELF and its map
- `f1a8795` Check the generated A2L against the running image

# xcp-tooling

Tools for measuring and calibrating embedded software over XCP (ASAM MCD-1
XCP, the Universal Measurement and Calibration Protocol): a small C server to
build into the firmware, and Rust tools for the PC that talk to it.

The purpose is to make a variable in a running microcontroller visible and
tunable with two lines of code and no commercial tool: annotate the variable,
build, and plot or change it from the PC.

```c
#include <xcp.h>

static uint32_t XCP_MEAS(counter, "10ms");   /* a value to watch */
static float    XCP_CAL(gain);               /* a value to tune */

void setup() { XCP_BEGIN(Serial); }          /* or TCP, or a CAN driver */
void loop()  { XCP_POLL(); XCP_EVENT("10ms"); }
```

## Downloads

Ready-built packages are on the
[releases page](https://github.com/dapperfu/xcp-tools-rs/releases):

| System | File |
| --- | --- |
| Windows 10 and 11 (x64) | `xcp-tools-<tag>-windows-10-11-x64-setup.exe`, see [Windows programs and installer](#windows-programs-and-installer) |
| Ubuntu 24.04 and 26.04 (amd64) | `xcp-tools-<tag>-ubuntu-24.04-26.04-amd64.deb`, installed with `sudo apt install ./<file>` |

One `.deb` serves both Ubuntu versions: it is built on 24.04, and its
dependencies are the same on 26.04. The installer is not signed, so Windows
SmartScreen may ask before it runs.

Pushing a tag `vX.Y.Z` builds, tests and publishes both packages
([`release.yml`](.github/workflows/release.yml)). The last two releases are
kept; older ones are deleted, their tags are not.

## What is here

| Folder | Contents |
| --- | --- |
| [`server-c/`](server-c), [`server-rust/`](server-rust) | Two demo servers with the same signals, served at once over XCP on CAN (`vcan0`, ids 0x7E0/0x7E1; Linux SocketCAN, or vcan-rs on Windows) and XCP on Ethernet (TCP and UDP on 0.0.0.0:5555; one master at a time, a CONNECT takes over), one on the C reference core and one on the Rust one. Measurements `sig_sine`, `sig_square`, `sig_sawtooth`, `counter_u8_value`, `counter_u16_value`; calibrations `<wave>_amplitude` (1), `<wave>_frequency` in Hz (1), `<wave>_phase` lag in degrees (0), and the counters `counter_u8` (+1 every 0.5 s) and `counter_u16` (+1 every 0.05 s), which wrap and can be written to any value. Each writes its A2L to `demo.a2l` in its folder. |
| [`server-reference/c/`](server-reference/c) | The XCP server (slave) in portable C99, with no heap and no OS required: memory read and write, one calibration page, dynamic DAQ lists with timestamps. Ports for Arduino (serial, UDP), ESP32 (TCP), FreeRTOS, bare metal, POSIX (TCP and UDP), Linux SocketCAN, and socketcand on Linux and Windows. It is laid out as an Arduino and PlatformIO library (`library.properties`, `library.json`), with examples in `server-reference/c/examples` and host tests in `server-reference/c/tests`. |
| [`server-reference/c/CONTRACT.md`](server-reference/c/CONTRACT.md) | The wire contract between server and client: framing per transport, the commands and their answers, DAQ packet layout, the annotation macros. |
| [`server-reference/rust/`](server-reference/rust) | The same server in Rust (`no_std`, no heap): crates `xcp-server`, `xcp-wire`, `xcp-host` and `xcp-server-macros`, with `#[measurement]` and `#[calibration]` in place of the C macros, and transports for `embedded-can`, `embedded-io`, TCP, UDP, SocketCAN and socketcand. It is tested against the C core. See its [README](server-reference/rust/README.md). |
| [`client/xcp-proto`](client/xcp-proto) | Rust library: the XCP master over TCP, serial, SocketCAN and socketcand, DAQ decoding, flash programming, and a mock server for tests. Its packets are those of `server-reference/rust/xcp-wire`, the crate the Rust server uses. |
| [`client/xcp-a2l`](client/xcp-a2l) | Rust library and command line tool that writes the A2L file of a firmware build from its ELF file (DWARF types, the `xcp_symbols` section), linker map and `nm` listing. Also reads the A2L subset the client needs. |
| [`client/xcp-client`](client/xcp-client) | Rust desktop application (egui): connect, list and plot measurements, edit calibrations, set up DAQ, flash servers that offer it, and a command log. Without its `desktop` feature it is a library that runs in a web page, over a transport of that page. |
| [`client/xcp-gui`](client/xcp-gui) | Rust desktop application (egui): a front end that runs `xcp-a2l`, `xcp-client` and the demo servers from forms and shows their output. `make gui` puts those programs inside it, so that `xcp-gui` works as a single file. |
| [`plans/`](plans) | The plan the first version was built from, with what is in and out of scope, and the plan of the Rust server. |
| [`UPDATES.md`](UPDATES.md) | Back-ported history of the reconstructed 0.x feature versions, from the first working build. |
| [`reference/`](reference) | Public documents on the protocol: the AUTOSAR XCP specification and the table of contents of the ASAM protocol layer standard. |

Not included: STIM, seed and key, and Vector XL hardware. The client can flash
a server (PGM), but the servers here cannot be flashed.

## Flashing

`xcp-client` programs the flash of any XCP server that sets the PGM bit in its
CONNECT response, such as a boot loader. The **Flash** tab takes an Intel HEX,
S-record, ELF or binary file, shows which sectors it will erase, and asks
before it starts. Without a window:

```bash
xcp-client --headless --transport tcp --target 192.168.0.10:5555 --flash firmware.hex
```

It erases the sectors the file lies in, programs them, reads them back and
restarts the server. Sectors are erased whole, including what the file does not
fill. If the run fails after the erasure has begun, the server is not
restarted, so that it can be flashed again. `--no-verify` and `--no-reset` leave
out the last two steps, and a `.bin` file needs `--flash-address`.

A server is refused, before anything is erased, when its flash is locked with
seed and key, when it needs compressed or encrypted data or the functional
access mode, or when the file does not fit its sectors. The simulator can be
flashed, to try this without hardware.

## Building

The top-level `Makefile` runs the build and housekeeping tasks; `make` alone
lists them. It needs CMake and a C compiler for the server (on Windows from MSYS2, see below) and Rust
1.95 or newer for the client tools and the Rust server.

| Command | Result |
| --- | --- |
| `make setup` | prepare a fresh checkout: git submodules, rustfmt and clippy |
| `make build` | the server into `server-reference/c/build`, the Rust server into `server-reference/rust/target/release`, the client tools and the GUI into `client/target/release` (`make server`, `make server-rust`, `make client`, `make gui` for one of them) |
| `make test` | the server's tests (ctest, and the Rust master against its demo ECU), the Rust server's (`make test-server-rust`: against the C core, its transports, its demo ECU) and the client's (`cargo test`) |
| `make run-demo-c`, `make run-demo-rust` | bring up `vcan0` (`CAN_IF=...`, needs sudo the first time) and run the C or Rust demo server; then `make run A2L=server-c/demo.a2l` (or `server-rust/demo.a2l`) |
| `make demo` | run `xcp_demo`, a demo ECU on TCP and UDP port 5555 (`PORT=...`), for trying the client without hardware; `make demo-rust` runs the one of the Rust server |
| `make run` | run the desktop client |
| `make run-gui` | run the front end of all the tools (`BUILD=<folder>` opens a build folder) |
| `make install` | install `xcp-a2l`, `xcp-client` and `xcp-gui` into `~/.local/bin` (`PREFIX=...`) |
| `make uninstall` | remove `xcp-a2l`, `xcp-client` and `xcp-gui` from `~/.local/bin` |
| `make deb` | `.deb` of the host tools and the two demo servers, named `{proj}-{tag}_{date}{time}[+dirty].deb`, installed under `/opt/xcp-tools` with each program on `PATH` |
| `make deb-install` | build that `.deb` and install it with `sudo apt install` |
| `make win` | on Windows: each program as a standalone `.exe` in `build/win/bin`, and a self-extracting installer of them for `C:\e200-toolchain` in `build/win` |
| `make fmt`, `make lint` | format the Rust code, run clippy |
| `make check` | format check, clippy and all tests |
| `make clean` | remove `server-reference/c/build`, `server-reference/rust/target`, `client/target`, the `.deb` and the Windows installer |

`make deb` writes `build/deb/xcp-tools-<tag>_<date><time>[+dirty].deb`.
It packages the PC programs `xcp-a2l` and `xcp-client` and the demo servers
`xcp_demo_c` and `xcp-demo-rust`. Their A2L files are
`/opt/xcp-tools/share/a2l/<program>.a2l` and their client sessions
`/opt/xcp-tools/share/examples/<demo>/client.toml`. Installing that package
puts the programs in `/opt/xcp-tools/bin`, links them from `/usr/bin` so they
are on the default `PATH`, and adds `/opt/xcp-tools/bin` to `PATH` for login
shells:

```bash
make deb-install
```

`apt` also installs the desktop libraries `xcp-client` loads.

### CAN on Windows

The demo servers and the client reach CAN through
the vcan-rs project, whose `vcan-gateway` offers each of its interfaces with the
socketcand protocol. `vcan0` must be started there and the gateway must run
(the vcan-rs window starts both). Then, from an MSYS2 shell with CMake and GCC:

```bash
make run-demo-rust
```

```bash
make run-client-rust
```

`make run-demo-c` and `make run-client-c` are the same for the C server. A CAN
interface is named in one of these ways, on the command line, in a session file
and in the windows:

| Name | Interface |
| --- | --- |
| `vcan0` | On Linux that SocketCAN interface, on Windows that interface of vcan-rs on this computer (127.0.0.1:29537) |
| `vcan0@vcan-rs (can://127.0.0.1:29537)` | What **Copy socketcand** in vcan-rs copies |
| `can0@host:29536` | An interface of any socketcand server, also from Linux. Without a port, 29537 is used |
| `vector1`, `vector2` | Only for the servers, on Windows: virtual CAN channel 1 or 2 of the Vector driver, see [CANape](#canape) |

A server ends with an error when the gateway stops.

### CANape

On Windows the servers can use the virtual CAN channels of the Vector driver,
which CANape sees too, so neither CAN hardware nor vcan-rs is needed. The
driver and `vxlapi64.dll` come with CANape; a server loads the DLL when it
opens the channel, from its own folder, System32 or the installed CANape.

1. Build a server and its A2L with `make demo-c` or `make demo-rust-server`.
2. Start it on a channel: `server-c/build/xcp_demo_c.exe vector1` or
   `server-rust/target/release/xcp-demo-rust.exe vector1`.
3. In CANape create an XCP device from `server-c/demo.a2l` or
   `server-rust/demo.a2l`, on the CAN channel that is mapped to channel 1 of
   the virtual CAN bus (Vector Hardware Manager shows and changes the mapping).
   The A2L has the identifiers, 0x7E0 and 0x7E1.

If CANape reports "permanent offline mode" or "'Restricted or analysis mode'
active", it has found no CANape licence and lets no device go online, whatever
the server or A2L.

The driver may connect both virtual channels to one bus: a frame sent on one is
then received on the other as well. Servers that run at the same time therefore
need different identifiers, given after the channel (`vector2 0x7E2 0x7E3`) and
changed in the CANape device too. The two demo servers also share port 5555, so
only one of them can run at a time.

### Windows programs and installer

`make win` builds `xcp-a2l`, `xcp-client`, `xcp-gui` and the two demo servers
into `build/win/bin`. Each `.exe` runs on its own: copy it anywhere and call it
from a terminal or a build script. It needs no other file and no Visual C++
runtime.

`xcp-gui.exe` also contains the other four. It writes a tool to
`%LOCALAPPDATA%\xcp-tools` when it first starts it, and always runs its own
copies, not those beside it or on `PATH`. While a demo server runs, **Use in
client** fills in the client's form for it.

The same programs are packed into
`build/win/xcp-tools-<tag>_<date><time>[+dirty]-setup.exe`. Run it from an
MSYS2 shell with Rust, NSIS, CMake and GCC
(`pacman -S mingw-w64-ucrt-x86_64-{nsis,cmake,ninja,gcc}`).

The installer proposes `C:\e200-toolchain`, adds the programs to its `bin`
folder and an "XCP Tools" entry to the Start menu, and needs no administrator
rights. `/S` installs silently and `/D=<folder>` changes the folder.
Uninstalling removes only those files, never the toolchain. `PATH` is not
changed. The demo servers' A2L files and client sessions are in
`share\xcp-tools`.

### A2L files

An A2L file for a firmware build, once `xcp-a2l` is installed:

```bash
xcp-a2l --elf app.elf --map app.map --out app.a2l
```

Or name the build folder. It must hold one `.elf`; the `.map`, `.sym` or
`.sys` (`nm -S` listing) and `.a2l` with the same name are used when present,
and the result is `<name>.a2l` in that folder:

```bash
xcp-a2l path/to/build
```

In a PlatformIO project the library does this after each link, when `xcp-a2l`
is on `PATH` (`server-reference/c/scripts/xcp_pio.py`).

## License

MIT, see [`LICENSE`](LICENSE).

## Logos

<p>
  <a href="docs/logos/XCP%20Client%20Automotive%20Diagnostics%20Logo-1.png"><img src="docs/logos/XCP%20Client%20Automotive%20Diagnostics%20Logo-1.png" alt="XCP Client Automotive Diagnostics Logo" width="180"></a>
  <a href="docs/logos/CAN%20Bus%20XCP%20Client%20Logo-2.png"><img src="docs/logos/CAN%20Bus%20XCP%20Client%20Logo-2.png" alt="CAN Bus XCP Client Logo" width="180"></a>
  <a href="docs/logos/XCP%20Client%20Waveform%20Connector%20Icon-3.png"><img src="docs/logos/XCP%20Client%20Waveform%20Connector%20Icon-3.png" alt="XCP Client Waveform Connector Icon" width="180"></a>
  <a href="docs/logos/Open-Source%20Car%20Network%20Logo-5.png"><img src="docs/logos/Open-Source%20Car%20Network%20Logo-5.png" alt="Open-Source Car Network Logo" width="180"></a>
  <a href="docs/logos/ECU%20Waveform%20Connector%20Badge-6.png"><img src="docs/logos/ECU%20Waveform%20Connector%20Badge-6.png" alt="ECU Waveform Connector Badge" width="180"></a>
</p>

# xcp-tools (Python)

Python bindings to the Rust XCP master of xcp-tooling. The crates under
[`../client`](../client) do the work: `xcp-proto` speaks XCP (CONNECT,
UPLOAD, DOWNLOAD, dynamic DAQ) over TCP, UDP, CAN or a serial line,
and `xcp-a2l` reads the A2L file. This package wraps them with
[PyO3](https://pyo3.rs) and adds a small Python layer to read, write and
measure objects by their A2L names.

```python
import xcp_tools

client = xcp_tools.Client.socketcan("vcan0", tx_id=0x7E0, rx_id=0x7E1)
with xcp_tools.Session(client, "LED_Blink_XCP_MPC5744P.a2l") as s:
    print(s.read("red_rate"))           # 250
    s.write("red_rate", 100)            # DOWNLOAD
    s["green_enabled"] = 0              # same as s.write(...)
    for row in s.stream(["red_led", "potentiometer"], event="10ms", duration=1.0):
        print(row)                      # {'red_led': 1, 'potentiometer': 0, 't': 0.01}
```

## Build and install

You need a Rust toolchain (edition 2024) and Python 3.9 or newer.

```bash
cd xcp-tools-pyo3
python3 -m venv .venv
.venv/bin/pip install maturin pytest
VIRTUAL_ENV=$PWD/.venv .venv/bin/maturin develop --release
```

In PowerShell on Windows:

```powershell
py -m venv .venv
.venv\Scripts\pip install maturin pytest
.venv\Scripts\activate
maturin develop --release
```

Python and Rust must have the same width: with a 32-bit Python, first run
`rustup target add i686-pc-windows-msvc` and add
`--target i686-pc-windows-msvc`.

`maturin develop` builds the extension and installs the package editable
into the venv. Set `VIRTUAL_ENV` as shown if your shell already has another
venv active, or maturin installs into that one. `maturin build --release`
writes a wheel to `target/wheels/` instead.

## API

### `xcp_tools.Client`: the connection

Each constructor opens a transport. Call `connect()` before anything else.
Every command releases the GIL while it waits, so other Python threads keep
running.

| Constructor | Transport |
| --- | --- |
| `Client.tcp("127.0.0.1:5555", timeout=1.0)` | XCP on TCP |
| `Client.udp("127.0.0.1:5555")` | XCP on UDP |
| `Client.socketcan("can0", tx_id=0x7E0, rx_id=0x7E1, extended=False, pad=True)` | XCP on CAN (SocketCAN on Linux, vcan-rs on Windows, or `"can0@host:port"` for a socketcand server) |
| `Client.serial("/dev/ttyUSB0", baud=115200)` | XCP on SxI |

| Method | Does |
| --- | --- |
| `connect()` | CONNECT, returns a dict (byte order, MAX_CTO/DTO, resources) |
| `disconnect()`, `get_status()`, `synch()`, `get_id(1)` | the commands of the same name |
| `read_memory(addr, length, ext=0)` | SET_MTA and UPLOAD, returns `bytes` |
| `write_memory(addr, data, ext=0)` | SET_MTA and DOWNLOAD |
| `command(bytes)` | a raw command packet, returns the response |
| `daq_info()`, `daq_events()` | the DAQ processor and its event channels |
| `start_daq([(addr, size, event, prescaler[, ext]), ...])` | sets up dynamic DAQ lists and starts them |
| `poll_daq(timeout=0.1)` | returns decoded samples `[(signal index, timestamp, bytes), ...]` |
| `stop_daq()` | stops the DAQ lists |

Errors raise `XcpException`. `XcpTimeout` means the server did not answer.
`XcpServerError` means the server sent an ERR packet; its `args` hold the
message, the command and the error code.

### `xcp_tools.A2l`: the description

`A2l.from_file(path)` or `A2l(text)` reads an A2L file. `measurements()`,
`characteristics()` and `events()` return lists of dicts. `get(name)` returns
one object with its address, length, datatype, limits, event channel and
compu method.

### `xcp_tools.Session`: by name

`Session(client, a2l)` puts the two together:

- `read(name)`, `read_many(names)`, `s[name]`: reads and decodes the
  value, applying the compu method (pass `physical=False` for raw values).
- `write(name, value)`, `s[name] = value`: checks the A2L limits, encodes
  in the server's byte order and downloads. A MEASUREMENT can only be
  written with `force=True`.
- `stream(names, event=None, duration=None)`: runs DAQ and yields one dict
  per event cycle. `measure(names, duration)` collects them in a list.

`xcp_tools.encode` and `xcp_tools.decode` convert between A2L datatypes and
Python numbers.

### `xcp_tools.sil.SilBoard`: the DEVKIT-MPC5744P in QEMU

`SilBoard(elf, can_if="vcan0")` runs a flash file (the ELF) on the
`devkit-mpc5744p` machine of the e200 QEMU fork, with the SIL harness
attached (`sil=` on the machine, `scripts/e200_sil.py` in the QEMU source
tree). It also bridges FlexCAN_0 to a CAN interface, SocketCAN on Linux and
vcan-rs on Windows, so the `Client.socketcan` master talks to the firmware
as it would to a board on a real bus. `can_if` is spelled as for
`Client.socketcan`, `"vcan0@host:port"` included. The harness acts as the hardware around the MCU:

| Method | Board |
| --- | --- |
| `press("SW1")`, `release("SW1")`, `click("SW2")` | push buttons SW1 (PF12), SW2 (PF13) |
| `set_potentiometer(0..4095)` | RV1 on ADC1_AN6 (PE12) |
| `led("red")`, `leds()` | the RGB LED D7, as its pins drive it |
| `watch_leds(seconds)` | when each LED changed, in QEMU virtual time |
| `sample(id)`, `drive(id, value)` | any harness signal (`pad:PC11`, `J1-2`, ...) |

The machine runs free, not in lockstep, so XCP commands are answered at any
time. The harness reads the LEDs at the pins, independently of what the
firmware writes into `red_led`, so a test can check one against the other.

A socketcand server, so any interface on Windows, needs a QEMU build with
the `can-host-socketcand` object. `qemu-system-e200 -object help` lists it.

Paths come from the environment, with defaults for this workstation:

| Variable | Default on Linux | Default on Windows |
| --- | --- | --- |
| `E200_QEMU` | `qemu-system-e200` or `qemu-system-ppc` in `/opt/e200-toolchain/bin`, then in the PATH | the same in `C:\e200-toolchain\bin`, then in the PATH |
| `E200_QEMU_SRC` | `/projects/qemu/qemu-powerpc-e200-eabi` | `C:\projects\qemu-powerpc-e200-eabi` |
| `LED_BLINK_DIR` (examples, tests) | `/projects/DEVKIT-MPC5744P-Examples/examples/applications/LED_Blink_XCP_MPC5744P` | the same |

The CAN interface must exist before the examples run. On Linux:

```bash
sudo ip link add vcan0 type vcan && sudo ip link set vcan0 up
```

On Windows, start `vcan0` in vcan-rs and keep `vcan-gateway` running.

## Examples: LED_Blink_XCP_MPC5744P

The examples in [`examples/`](examples) use the A2L file and flash file
(`LED_Blink_XCP_MPC5744P.a2l`, `.elf`) of the LED_Blink_XCP_MPC5744P
project. The firmware blinks the three colours of D7 at their own rates.
XCP on CAN (500 kbit/s, master 0x7E0, board 0x7E1) can read and change:

| Object | Kind | Meaning |
| --- | --- | --- |
| `red_rate`, `green_rate`, `blue_rate` | CHARACTERISTIC, ULONG | half period in ms (250, 500, 1000) |
| `red_enabled`, `green_enabled`, `blue_enabled` | CHARACTERISTIC, UBYTE | 0 keeps the LED off |
| `red_led`, `green_led`, `blue_led` | MEASUREMENT, UBYTE | 1 while the LED is on |
| `button1`, `button2` | MEASUREMENT, UBYTE | 1 while SW1/SW2 is pressed (debounced) |
| `potentiometer` | MEASUREMENT, UWORD | ADC value of RV1, 0..4095 |

| Example | Shows |
| --- | --- |
| [`01_read_parameters.py`](examples/01_read_parameters.py) | connect, list the A2L objects, read each one |
| [`02_toggle_leds.py`](examples/02_toggle_leds.py) | write `<color>_enabled` and check the D7 pins on the harness |
| [`03_blink_rates.py`](examples/03_blink_rates.py) | write new rates and time the LEDs on the harness |
| [`04_buttons_and_potentiometer.py`](examples/04_buttons_and_potentiometer.py) | press SW1/SW2 and turn RV1 on the harness, read them over XCP |
| [`05_daq_stream.py`](examples/05_daq_stream.py) | DAQ on the "10ms" event while the harness plays the inputs |
| [`06_buttons_drive_leds.py`](examples/06_buttons_drive_leds.py) | a control loop in Python: buttons switch LEDs off, the knob sets the green rate |

Run one with the package's venv:

```bash
.venv/bin/python examples/03_blink_rates.py
```

Each example starts QEMU, connects, runs and stops QEMU again. Options:
`--a2l` and `--elf` choose other files, and `--can-if` another interface.
`--board` talks to a real DEVKIT-MPC5744P on `--can-if` (for example `can0`
at 500 kbit/s) instead of starting QEMU. Examples 02 to 04 need the harness
to see the pins, so they refuse `--board`.

Output of `03_blink_rates.py` in QEMU:

```text
rates {'red_rate': 100, 'green_rate': 200, 'blue_rate': 400}
  red   set   100 ms  measured   108.4 ms  (21 changes)
  green set   200 ms  measured   225.5 ms  (10 changes)
  blue  set   400 ms  measured   429.3 ms  (5 changes)
```

The A2L file holds the addresses of the build next to it. If you rebuild the
firmware, use the A2L file written with that HEX/ELF.

## Tests

```bash
.venv/bin/python -m pytest
```

`tests/test_offline.py` needs nothing else. `tests/test_sil.py` runs the LED
firmware in QEMU over `vcan0` and is skipped when QEMU, its source tree or
the interface is missing.

## Layout

```text
Cargo.toml, src/lib.rs      the extension module xcp_tools._native (PyO3)
pyproject.toml              maturin build, package xcp-tools
python/xcp_tools/           Session, codec, sil, type stubs
examples/                   the LED_Blink_XCP_MPC5744P examples
tests/                      pytest
```

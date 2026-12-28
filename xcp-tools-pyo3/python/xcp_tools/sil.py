"""Run a DEVKIT-MPC5744P image in the e200 QEMU fork with its SIL harness.

The harness interface (`sil=` on the machine, `scripts/e200_sil.py` in the
QEMU source tree) lets a test press the buttons, turn the potentiometer and
see the LED pins as the board model drives them, while XCP runs over a CAN
interface bridged into the machine:

    with SilBoard(elf, can_if="vcan0") as board:
        board.press("SW1")
        board.led("red")      # True while D7 red is lit

The machine runs free (not lockstep): QEMU keeps time on its own, so an
XCP master on the host can talk to it at any moment.
"""

from __future__ import annotations

import importlib.util
import os
import shutil
import subprocess
import tempfile
import time
from pathlib import Path
from typing import Any, Dict, List, Optional, Union

PathLike = Union[str, "os.PathLike[str]"]

DEFAULT_QEMU_SRC = "/projects/qemu/qemu-powerpc-e200-eabi"
DEFAULT_QEMU = "/opt/e200-toolchain/bin/qemu-system-ppc"

LEDS = {"red": "led:D7-red", "green": "led:D7-green", "blue": "led:D7-blue"}
PARTS = {"SW1": "part:SW1", "SW2": "part:SW2", "RV1": "part:RV1"}


def _load_harness(qemu_src: Path) -> Any:
    path = qemu_src / "scripts" / "e200_sil.py"
    if not path.exists():
        raise FileNotFoundError(
            f"{path} not found: set E200_QEMU_SRC to the e200 QEMU source tree")
    spec = importlib.util.spec_from_file_location("e200_sil", path)
    mod = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(mod)
    return mod


def find_qemu() -> str:
    """qemu-system-ppc of the e200 fork: $E200_QEMU, the toolchain, the PATH."""
    for cand in (os.environ.get("E200_QEMU"), DEFAULT_QEMU, shutil.which("qemu-system-ppc")):
        if cand and os.access(cand, os.X_OK):
            return cand
    raise FileNotFoundError("qemu-system-ppc of the e200 fork not found; set E200_QEMU")


class SilBoard:
    """A DEVKIT-MPC5744P in QEMU with the SIL harness and CAN on `can_if`.

    `elf` is the image to run (the flash file). `can_if` is a SocketCAN
    interface that must exist and be up (``sudo ip link add vcan0 type
    vcan && sudo ip link set vcan0 up``); pass None to run without CAN.
    """

    def __init__(self, elf: PathLike, can_if: Optional[str] = "vcan0",
                 qemu: Optional[str] = None, qemu_src: Optional[PathLike] = None,
                 machine: str = "devkit-mpc5744p", boot_wait: float = 0.5):
        self.elf = Path(elf)
        if not self.elf.exists():
            raise FileNotFoundError(self.elf)
        self.can_if = can_if
        self.qemu = qemu or find_qemu()
        self.qemu_src = Path(qemu_src or os.environ.get("E200_QEMU_SRC", DEFAULT_QEMU_SRC))
        self.machine = machine
        self.boot_wait = boot_wait
        self._sil = _load_harness(self.qemu_src)
        self._tmp: Optional[tempfile.TemporaryDirectory] = None
        self.proc: Optional[subprocess.Popen] = None
        self.h: Any = None

    # ------------------------------------------------------------ life cycle
    def start(self) -> "SilBoard":
        if os.name == "nt":
            # Neither the harness's Unix socket nor can-host-socketcan exists there.
            raise NotImplementedError(
                "SilBoard needs Linux: QEMU on Windows cannot join a CAN interface yet")
        self._tmp = tempfile.TemporaryDirectory(prefix="xcp-tools-sil-")
        d = Path(self._tmp.name)
        machine = f"{self.machine},sil=sil"
        extra: List[str] = []
        if self.can_if:
            machine += ",canbus0=canbus0"
            extra += ["-object", "can-bus,id=canbus0",
                      "-object", f"can-host-socketcan,id=canhost0,if={self.can_if},canbus=canbus0"]
        cmd = [self.qemu, "-M", machine, *extra,
               "-chardev", f"socket,id=sil,path={d / 'sil'},server=on,wait=off",
               "-display", "none", "-monitor", "none",
               "-serial", "null", "-serial", "null",
               "-kernel", str(self.elf)]
        self.log = open(d / "qemu.log", "wb")
        self.proc = subprocess.Popen(cmd, stdout=self.log, stderr=subprocess.STDOUT)
        try:
            self.h = self._sil.Harness(str(d / "sil"), timeout=10, connect_timeout=10)
            self.h.hello(mode="free")
        except Exception:
            self.stop()
            raise
        time.sleep(self.boot_wait)  # let the image boot and its CAN come up
        return self

    def stop(self) -> None:
        if self.h is not None:
            try:
                self.h.close()
            except Exception:
                pass
            self.h = None
        if self.proc is not None:
            self.proc.kill()
            self.proc.wait()
            self.proc = None
        if self._tmp is not None:
            self.log.close()
            self._tmp.cleanup()
            self._tmp = None

    def __enter__(self) -> "SilBoard":
        return self.start()

    def __exit__(self, *exc: Any) -> None:
        self.stop()

    @property
    def running(self) -> bool:
        return self.proc is not None and self.proc.poll() is None

    # ------------------------------------------------------------ harness
    def info(self) -> Dict[str, Any]:
        """What the board offers (the answer to HELLO)."""
        return self.h.ready

    def sample(self, signal: str) -> Any:
        """The present value of a harness signal ("led:D7-red", "pad:PC11")."""
        return self.h.sample(signal).get("value")

    def drive(self, signal: str, value: Any = None, **kw: Any) -> None:
        self.h.drive(signal, value, **kw)

    # ------------------------------------------------------------ the board
    def press(self, button: str) -> None:
        """Press SW1 or SW2 (held until `release`)."""
        self.drive(PARTS[button], 1)

    def release(self, button: str) -> None:
        self.drive(PARTS[button], 0)

    def click(self, button: str, hold: float = 0.1) -> None:
        """Press a button for `hold` seconds (the firmware debounces 30 ms)."""
        self.press(button)
        time.sleep(hold)
        self.release(button)

    def set_potentiometer(self, value: int) -> None:
        """Turn RV1: 0 (one end) .. 4095 (the other), as the ADC reads it."""
        self.drive(PARTS["RV1"], int(value))

    def led(self, color: str) -> bool:
        """True while the D7 LED of `color` ("red", "green", "blue") is lit."""
        # the D7 pins are active low: the harness reports the LED itself
        return self.h.sample(LEDS[color]).get("led") == "on"

    def leds(self) -> Dict[str, bool]:
        return {c: self.led(c) for c in LEDS}

    def watch_leds(self, seconds: float, period: float = 0.01) -> Dict[str, List[float]]:
        """Sample the LEDs for `seconds`; returns each LED's change times.

        Times are QEMU virtual time in seconds from the first sample, so
        they are not bent by how fast the host runs the machine.
        """
        changes: Dict[str, List[float]] = {c: [] for c in LEDS}
        last: Dict[str, Optional[str]] = {c: None for c in LEDS}
        t0 = None
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            for c, sig in LEDS.items():
                r = self.h.sample(sig)
                t0 = r["t"] if t0 is None else t0
                if last[c] is not None and r["led"] != last[c]:
                    changes[c].append((r["t"] - t0) / 1e9)
                last[c] = r["led"]
            time.sleep(period)
        return changes

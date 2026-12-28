"""End to end against LED_Blink_XCP_MPC5744P in QEMU (skipped without it)."""

import os
import socket
import time
from pathlib import Path

import pytest

import xcp_tools
from xcp_tools import sil

PROJECT = Path(os.environ.get(
    "LED_BLINK_DIR",
    "/projects/DEVKIT-MPC5744P-Examples/examples/applications/LED_Blink_XCP_MPC5744P"))
CAN_IF = os.environ.get("XCP_CAN_IF", "vcan0")


def _find_can():
    if os.name == "nt" or "@" in CAN_IF:
        _, host, port = sil._socketcand_target(CAN_IF)
        socket.create_connection((host, port), timeout=2).close()
    else:
        socket.if_nametoindex(CAN_IF)


def _available():
    try:
        sil.find_qemu()
        _find_can()
    except (FileNotFoundError, OSError):
        return False
    qsrc = Path(os.environ.get("E200_QEMU_SRC", sil.DEFAULT_QEMU_SRC))
    return (PROJECT / "LED_Blink_XCP_MPC5744P.elf").exists() and (qsrc / "scripts/e200_sil.py").exists()


pytestmark = pytest.mark.skipif(not _available(), reason="e200 QEMU, its source, the image or the CAN interface missing")


@pytest.fixture(scope="module")
def target():
    with sil.SilBoard(PROJECT / "LED_Blink_XCP_MPC5744P.elf", can_if=CAN_IF) as board:
        client = xcp_tools.Client.socketcan(CAN_IF)
        with xcp_tools.Session(client, PROJECT / "LED_Blink_XCP_MPC5744P.a2l") as s:
            yield s, board


def test_parameters(target):
    s, _ = target
    assert s.read_many(["red_rate", "green_rate", "blue_rate"]) == {
        "red_rate": 250, "green_rate": 500, "blue_rate": 1000}


def test_disable_led(target):
    s, board = target
    s.write("red_enabled", 0)
    time.sleep(0.05)
    assert not any(board.led("red") for _ in range(20))
    s.write("red_enabled", 1)


def test_button_and_pot(target):
    s, board = target
    board.press("SW2")
    board.set_potentiometer(1234)
    time.sleep(0.15)
    assert s.read("button2") == 1 and s.read("potentiometer") == 1234
    board.release("SW2")


def test_daq(target):
    s, _ = target
    rows = s.measure(["red_led", "potentiometer"], duration=0.5)
    assert rows and all(set(r) == {"red_led", "potentiometer", "t"} for r in rows)

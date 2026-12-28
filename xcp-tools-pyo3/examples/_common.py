"""Shared setup of the LED_Blink_XCP_MPC5744P examples.

Every example runs the firmware in the e200 QEMU fork with its SIL harness
(the default) or talks to a real DEVKIT-MPC5744P on a CAN interface
(--board). The A2L and flash files default to the ones of the example
project; override them with --a2l and --elf, or with $LED_BLINK_DIR.
"""

from __future__ import annotations

import argparse
import contextlib
import os
from pathlib import Path
from typing import Iterator, Optional, Tuple

import xcp_tools
from xcp_tools.sil import SilBoard

PROJECT = Path(os.environ.get(
    "LED_BLINK_DIR",
    "/projects/DEVKIT-MPC5744P-Examples/examples/applications/LED_Blink_XCP_MPC5744P"))
A2L = PROJECT / "LED_Blink_XCP_MPC5744P.a2l"
ELF = PROJECT / "LED_Blink_XCP_MPC5744P.elf"


def parser(description: str) -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(description=description)
    ap.add_argument("--a2l", type=Path, default=A2L, help="A2L file (default: %(default)s)")
    ap.add_argument("--elf", type=Path, default=ELF, help="flash file run in QEMU (default: %(default)s)")
    ap.add_argument("--can-if", default="vcan0", help="CAN interface: SocketCAN on Linux, vcan-rs on Windows, "
                    "or vcan0@host:port for a socketcand server (default: %(default)s)")
    ap.add_argument("--board", action="store_true",
                    help="talk to a real board on --can-if instead of starting QEMU")
    return ap


@contextlib.contextmanager
def open_target(args: argparse.Namespace) -> Iterator[Tuple[xcp_tools.Session, Optional[SilBoard]]]:
    """Start the SIL board (unless --board) and connect XCP on CAN."""
    board = None if args.board else SilBoard(args.elf, can_if=args.can_if).start()
    try:
        client = xcp_tools.Client.socketcan(args.can_if, tx_id=0x7E0, rx_id=0x7E1)
        with xcp_tools.Session(client, args.a2l) as session:
            yield session, board
    finally:
        if board is not None:
            board.stop()


def need_board(board: Optional[SilBoard], what: str) -> SilBoard:
    if board is None:
        raise SystemExit(f"{what} needs the SIL harness; run without --board")
    return board


def lamp(on: bool) -> str:
    return "ON " if on else "off"

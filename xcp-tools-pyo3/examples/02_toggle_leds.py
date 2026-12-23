#!/usr/bin/env python3
"""Switch each LED off and on over XCP and see the pins on the SIL harness.

Writing <color>_enabled = 0 turns that LED off within one tick; the
harness reports what the D7 pin does, independent of the firmware.
"""

import time

from _common import lamp, need_board, open_target, parser

COLORS = ("red", "green", "blue")


def lit_during(board, color, seconds=0.6):
    """True if the LED was lit at any sample during `seconds`."""
    end = time.monotonic() + seconds
    seen = False
    while time.monotonic() < end:
        seen |= board.led(color)
        time.sleep(0.01)
    return seen


def main() -> None:
    args = parser(__doc__).parse_args()
    with open_target(args) as (s, board):
        board = need_board(board, "watching the LED pins")
        for color in COLORS:
            s.write(f"{color}_enabled", 0)
        time.sleep(0.05)
        print("all disabled  ->", {c: lamp(lit_during(board, c, 0.3)) for c in COLORS})

        for color in COLORS:
            s.write(f"{color}_enabled", 1)
            # a lit LED stays on for its rate, so wait up to 2 rates for it
            rate = s.read(f"{color}_rate") / 1000.0
            ok = lit_during(board, color, 2.2 * rate)
            print(f"{color:<5} enabled ->  harness sees D7-{color} {'lighting' if ok else 'DARK'}")
            s.write(f"{color}_enabled", 0)
            time.sleep(0.05)
            print(f"{color:<5} disabled -> harness sees D7-{color} {lamp(board.led(color))}")

        for color in COLORS:  # leave the board as the program starts
            s.write(f"{color}_enabled", 1)


if __name__ == "__main__":
    main()

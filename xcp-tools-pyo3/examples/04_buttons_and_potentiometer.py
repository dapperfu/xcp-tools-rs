#!/usr/bin/env python3
"""Press SW1/SW2 and turn RV1 on the SIL harness, read them back over XCP.

The firmware debounces the buttons (3 readings of its 10 ms loop) and
reads the potentiometer with ADC_1; XCP polls button1, button2 and
potentiometer (SHORT_UPLOAD).
"""

import time

from _common import need_board, open_target, parser


def settle():
    time.sleep(0.15)  # > debounce, also when QEMU runs slower than real time


def main() -> None:
    args = parser(__doc__).parse_args()
    with open_target(args) as (s, board):
        board = need_board(board, "pressing the buttons")
        names = ["button1", "button2", "potentiometer"]
        print("idle             ", s.read_many(names))
        for button, var in (("SW1", "button1"), ("SW2", "button2")):
            board.press(button)
            settle()
            print(f"{button} pressed      ", s.read_many(names))
            assert s.read(var) == 1
            board.release(button)
            settle()
            print(f"{button} released     ", s.read_many(names))
        for value in (0, 1024, 2048, 3072, 4095):
            board.set_potentiometer(value)
            settle()
            print(f"RV1 -> {value:4d}       potentiometer reads {s.read('potentiometer')}")


if __name__ == "__main__":
    main()

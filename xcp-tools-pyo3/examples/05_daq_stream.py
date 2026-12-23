#!/usr/bin/env python3
"""Measure the LEDs, buttons and potentiometer with DAQ on the "10ms" event.

While the stream runs, the harness presses the buttons and sweeps the
potentiometer, so the samples show the inputs changing.
"""

import threading
import time

from _common import lamp, open_target, parser

SIGNALS = ["red_led", "green_led", "blue_led", "button1", "button2", "potentiometer"]


def stimulus(board, stop):
    steps = [("press", "SW1"), ("release", "SW1"), ("press", "SW2"), ("release", "SW2")]
    for value, (action, button) in zip(range(0, 4096, 1024), steps):
        if stop.wait(0.4):
            return
        getattr(board, action)(button)
        board.set_potentiometer(value + 1023)


def main() -> None:
    ap = parser(__doc__)
    ap.add_argument("--seconds", type=float, default=2.0)
    args = ap.parse_args()
    with open_target(args) as (s, board):
        print("DAQ:", s.client.daq_info())
        stop = threading.Event()
        if board is not None:
            # the harness and XCP use separate sockets, so a thread is fine
            threading.Thread(target=stimulus, args=(board, stop), daemon=True).start()
        last = None
        n = 0
        for row in s.stream(SIGNALS, event="10ms", duration=args.seconds):
            n += 1
            key = tuple(row[k] for k in SIGNALS)
            if key != last:  # print only what changed
                print(f"t={row['t']:7.3f}s  R {lamp(row['red_led'])} G {lamp(row['green_led'])} "
                      f"B {lamp(row['blue_led'])}  SW1 {row['button1']} SW2 {row['button2']} "
                      f"pot {row['potentiometer']:4d}")
                last = key
        stop.set()
        print(f"{n} samples")


if __name__ == "__main__":
    main()

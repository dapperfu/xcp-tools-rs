#!/usr/bin/env python3
"""A host-side control loop: the buttons and the knob steer the LEDs.

Python reads the inputs over XCP and writes the parameters back:
  SW1 held       -> red LED off   (red_enabled = 0)
  SW2 held       -> blue LED off  (blue_enabled = 0)
  potentiometer  -> green blink rate, 50 .. 1000 ms
The script plays the buttons and the knob on the SIL harness and prints
what the LED pins do; with --board, press the real buttons instead.
"""

import threading
import time

from _common import lamp, open_target, parser


def control(s, seconds):
    end = time.monotonic() + seconds
    state = {}
    while time.monotonic() < end:
        v = s.read_many(["button1", "button2", "potentiometer"])
        want = {
            "red_enabled": 0 if v["button1"] else 1,
            "blue_enabled": 0 if v["button2"] else 1,
            "green_rate": 50 + v["potentiometer"] * 950 // 4095,
        }
        for name, value in want.items():
            if state.get(name) != value:
                s.write(name, value)
                state[name] = value
        time.sleep(0.02)


def script(board, stop):
    for action, arg in [("press", "SW1"), ("pot", 4095), ("release", "SW1"),
                        ("press", "SW2"), ("pot", 0), ("release", "SW2")]:
        if stop.wait(0.8):
            return
        print(f"  harness: {action} {arg}")
        board.set_potentiometer(arg) if action == "pot" else getattr(board, action)(arg)


def main() -> None:
    ap = parser(__doc__)
    ap.add_argument("--seconds", type=float, default=6.0)
    args = ap.parse_args()
    with open_target(args) as (s, board):
        stop = threading.Event()
        threads = [threading.Thread(target=control, args=(s, args.seconds), daemon=True)]
        if board is not None:
            board.set_potentiometer(2048)
            threads.append(threading.Thread(target=script, args=(board, stop), daemon=True))
        for t in threads:
            t.start()
        end = time.monotonic() + args.seconds
        while time.monotonic() < end:
            if board is not None:
                leds = board.leds()
                print(f"LEDs R {lamp(leds['red'])} G {lamp(leds['green'])} B {lamp(leds['blue'])}"
                      f"   green_rate {s.read('green_rate'):4d} ms")
            time.sleep(0.4)
        stop.set()
        for t in threads:
            t.join()
        for color in ("red", "blue"):
            s.write(f"{color}_enabled", 1)
        s.write("green_rate", 500)


if __name__ == "__main__":
    main()

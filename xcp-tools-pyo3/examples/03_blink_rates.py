#!/usr/bin/env python3
"""Change the blink rates over XCP and measure them on the SIL harness.

The rates are in ticks (1 ms). The harness reports the LED pins in QEMU
virtual time, so the measured periods match the firmware even when the
host runs the machine slower than real time.
"""

import statistics

from _common import need_board, open_target, parser

PLANS = [
    {"red_rate": 250, "green_rate": 500, "blue_rate": 1000},   # the program's values
    {"red_rate": 100, "green_rate": 200, "blue_rate": 400},
    {"red_rate": 50, "green_rate": 50, "blue_rate": 300},
]


def main() -> None:
    ap = parser(__doc__)
    ap.add_argument("--seconds", type=float, default=2.5, help="how long to watch each plan")
    args = ap.parse_args()
    with open_target(args) as (s, board):
        board = need_board(board, "timing the LED pins")
        for plan in PLANS:
            for name, ticks in plan.items():
                s.write(name, ticks)
            assert s.read_many(plan) == plan
            changes = board.watch_leds(args.seconds)
            print("rates", plan)
            for color, times in changes.items():
                gaps = [b - a for a, b in zip(times, times[1:])]
                want = plan[f"{color}_rate"]
                got = f"{statistics.median(gaps) * 1000:7.1f} ms" if gaps else "   (too few changes)"
                print(f"  {color:<5} set {want:5d} ms  measured {got}  ({len(times)} changes)")
        for name, ticks in PLANS[0].items():
            s.write(name, ticks)


if __name__ == "__main__":
    main()

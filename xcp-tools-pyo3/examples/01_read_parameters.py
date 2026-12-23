#!/usr/bin/env python3
"""Connect over XCP on CAN and print every A2L object with its value."""

from _common import open_target, parser


def main() -> None:
    args = parser(__doc__).parse_args()
    with open_target(args) as (s, _board):
        print("connected:", s.client.transport, s.info)
        print("events:", s.a2l.events())
        print("\nparameters (CHARACTERISTIC)")
        for c in s.a2l.characteristics():
            print(f"  {c['name']:<15} {c['datatype']:<6} @0x{c['address']:08X} = {s.read(c['name'])}")
        print("\nread only (MEASUREMENT)")
        for m in s.a2l.measurements():
            print(f"  {m['name']:<15} {m['datatype']:<6} @0x{m['address']:08X} = {s.read(m['name'])}")


if __name__ == "__main__":
    main()

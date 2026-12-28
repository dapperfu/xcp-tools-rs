#!/usr/bin/env python3
"""A demo ECU on the virtual CAN channels of the Vector driver (Windows).

usage: test_vector.py <xcp_demo_can> [ecu_interface [master_channel]]

The master here is a second program on the channel, as CANape is. Exits with
77 where the Vector driver is not installed.
"""
import ctypes
import os
import re
import shutil
import struct
import subprocess
import sys
import time
import winreg
from ctypes import byref, c_char_p, c_int, c_long, c_short, c_uint, c_uint64

SKIP = 77
EVENT = struct.Struct("<BBHHBBQIHHQ8sQ")
assert EVENT.size == 48


def python64():
    """Run this test in a 64-bit Python, as the library has 64 bits."""
    for python in (["python3"], ["python"], ["py", "-3-64"]):
        if not shutil.which(python[0]):
            continue
        size = subprocess.run([*python, "-c", "import struct; print(struct.calcsize('P'))"],
                              capture_output=True, text=True)
        if size.stdout.strip() == "8":
            sys.exit(subprocess.run([*python, *sys.argv]).returncode)
    print("skipped: no 64-bit Python")
    sys.exit(SKIP)


def library():
    names = ["vxlapi64.dll"]
    try:
        key = winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\VECTOR\CANape")
        names.append(winreg.QueryValueEx(key, "Path")[0].rstrip("\\") + r"\Exec64\vxlapi64.dll")
    except OSError:
        pass
    for name in names:
        try:
            return ctypes.WinDLL(name)
        except OSError:
            pass
    print("skipped: no vxlapi64.dll")
    sys.exit(SKIP)


class Channel:
    def __init__(self, number):
        self.xl = library()
        self.xl.xlGetChannelMask.restype = c_uint64
        for f in ("xlOpenDriver", "xlOpenPort", "xlActivateChannel", "xlReceive",
                  "xlCanTransmit", "xlClosePort"):
            getattr(self.xl, f).restype = c_short
        if self.xl.xlOpenDriver() != 0:
            print("skipped: no Vector driver")
            sys.exit(SKIP)
        self.mask = c_uint64(self.xl.xlGetChannelMask(1, 0, number - 1))
        if not self.mask.value:
            print("skipped: no virtual CAN channel", number)
            sys.exit(SKIP)
        self.port = c_long(-1)
        permission = c_uint64(0)
        self.ok(self.xl.xlOpenPort(byref(self.port), c_char_p(b"xcp-test"), self.mask,
                                   byref(permission), c_uint(4096), c_uint(3), c_uint(1)))
        self.ok(self.xl.xlActivateChannel(self.port, self.mask, c_uint(1), c_uint(0)))

    @staticmethod
    def ok(status):
        assert status == 0, f"XL status {status}"

    def send(self, can_id, data):
        event = ctypes.create_string_buffer(EVENT.pack(
            10, 0, 0, 0, 0, 0, 0, can_id, 0, len(data), 0, bytes(data).ljust(8, b"\0"), 0), 48)
        self.ok(self.xl.xlCanTransmit(self.port, self.mask, byref(c_uint(1)), event))

    def receive(self, can_id, timeout=2.0):
        """The data of the next frame with this identifier, or None."""
        end = time.monotonic() + timeout
        event = ctypes.create_string_buffer(48)
        while True:
            status = self.xl.xlReceive(self.port, byref(c_uint(1)), event)
            if status == 10:
                if time.monotonic() >= end:
                    return None
                time.sleep(0.0005)
                continue
            self.ok(status)
            tag, *_, got_id, flags, dlc, _, data, _ = EVENT.unpack(event.raw)
            if tag == 1 and not flags & 0xD1 and got_id == can_id:
                return data[:dlc]


program = os.path.abspath(sys.argv[1])
if ctypes.sizeof(ctypes.c_void_p) == 4:
    python64()
interface = sys.argv[2] if len(sys.argv) > 2 else "vector1"
can = Channel(int(sys.argv[3]) if len(sys.argv) > 3 else 1)


def command(*data):
    can.send(0x7E0, data)
    answer = can.receive(0x7E1)
    assert answer, f"no answer to {bytes(data).hex()}"
    return answer


# Another ECU or master with these identifiers would disturb the test.
can.send(0x7E0, [0xFF, 0])
if can.receive(0x7E1, 0.3) is not None:
    print("skipped: an XCP server is already on the channel")
    sys.exit(SKIP)

ecu = subprocess.Popen([program, interface], stdout=subprocess.PIPE,
                       stderr=subprocess.STDOUT, text=True)
try:
    line = ecu.stdout.readline()
    assert interface in line and "cmd 0x7E0" in line, line
    connected = command(0xFF, 0)
    assert connected[0] == 0xFF and connected[3] == 8, connected.hex()

    # Other identifiers, and the extended one of the same number.
    for other in (0x7E2, 0x800007E0):
        can.send(other, [0xFD])
    assert can.receive(0x7E1, 0.1) is None

    # 100 commands one after the other: an answer takes no timer period.
    start = time.monotonic()
    for _ in range(100):
        assert command(0xFD)[0] == 0xFF
    each = (time.monotonic() - start) * 10
    assert each < 10, f"{each:.1f} ms for a command"

    # A DAQ list with the low half of the counter, where the demo prints its address: one
    # packet per 10 ms raster, each value one more than the last.
    match = re.search(r"counter @ (?:0x)?([0-9A-Fa-f]+)", line)
    if match:
        address = int(match[1], 16).to_bytes(4, "little")
        for request in (
            [0xD6], [0xD5, 0, 1, 0], [0xD4, 0, 0, 0, 1], [0xD3, 0, 0, 0, 0, 1],
            [0xE2, 0, 0, 0, 0, 0], [0xE1, 0xFF, 2, 0, *address],
            [0xE0, 0, 0, 0, 0, 0, 1, 0], [0xDE, 1, 0, 0],
        ):
            answer = command(*request)
            assert answer[0] == 0xFF, (bytes(request).hex(), answer.hex())
        start = time.monotonic()
        packets = [can.receive(0x7E1) for _ in range(100)]
        seconds = time.monotonic() - start
        values = [int.from_bytes(p[1:3], "little") for p in packets]
        assert values == list(range(values[0], values[0] + 100)), values
        assert 0.8 < seconds < 1.3, f"100 packets in {seconds:.2f} s"
    can.send(0x7E0, [0xFE])
    assert ecu.poll() is None
finally:
    ecu.kill()
    ecu.wait()

# A channel that does not exist.
ecu = subprocess.run([program, "vector200"], capture_output=True, text=True, timeout=10)
assert ecu.returncode != 0 and "channel" in ecu.stderr, ecu
print("ok")

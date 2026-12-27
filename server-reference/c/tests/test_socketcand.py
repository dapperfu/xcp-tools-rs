#!/usr/bin/env python3
"""The CAN demo ECU on a stand-in for a socketcand server.

usage: test_socketcand.py <xcp_demo_can>
"""
import re
import socket
import subprocess
import sys

listener = socket.create_server(("127.0.0.1", 0))
listener.settimeout(10)
port = listener.getsockname()[1]
demo = [sys.argv[1], f"vcan0@test (can://127.0.0.1:{port})"]
received = b""


def element(sock):
    """The next "< .. >" from the ECU."""
    global received
    while b">" not in received:
        data = sock.recv(4096)
        assert data, "the ECU closed the connection"
        received += data
    text, received = received.split(b">", 1)
    return text.decode().strip("< ")


def command(sock, *data, tail=b" >"):
    """Send a command frame and return the response's bytes."""
    text = "".join(f"{b:02X}" for b in data)
    sock.sendall(f"< frame 7E0 1.000000 {text}".encode() + tail)
    return response(sock)


def response(sock):
    m = re.fullmatch(r"send 7E1 (\d) ((?:[0-9A-F]{2} ?)+)", element(sock))
    assert m, "not a frame of the ECU"
    data = bytes.fromhex(m[2])
    assert len(data) == int(m[1])
    return data


ecu = subprocess.Popen(demo, stdout=subprocess.PIPE, text=True)
try:
    sock, _ = listener.accept()
    sock.settimeout(10)
    sock.sendall(b"< hi >")
    assert element(sock) == "open vcan0"
    sock.sendall(b"< ok >")
    assert element(sock) == "rawmode"
    # Frames of others and other elements are skipped, one packet has a
    # separated byte, and the first command comes with the confirmation.
    sock.sendall(b"< ok >< frame 7E1 1.0 FF00 >< frame 000007E0 1.0 FF00 >")
    sock.sendall(b"< fdframe 7E0 00 1.0 FF00 >< error x >\n< frame 7E0 1.0 FF 00 >")
    connected = response(sock)
    assert connected[0] == 0xFF and connected[3] == 8, connected
    line = ecu.stdout.readline()
    address = int(line.split("counter @ ")[1], 16)
    assert address < 2**32, line

    # The counter counts 10 ms rasters, read with SHORT_UPLOAD.
    def counter():
        data = command(sock, 0xF4, 4, 0, 0, *address.to_bytes(4, "little"))
        assert data[0] == 0xFF, data
        return int.from_bytes(data[1:5], "little")

    first = counter()
    while counter() < first + 5:
        pass

    # A command in two parts.
    sock.sendall(b"< frame 7E0 1.000000 F")
    sock.sendall(b"D >")
    assert response(sock)[0] == 0xFF

    # The ECU ends, with an error, when the server goes away.
    sock.close()
    assert ecu.wait(10) == 1
finally:
    ecu.kill()

# A server that refuses the bus.
ecu = subprocess.Popen(demo, stderr=subprocess.PIPE, text=True)
try:
    sock, _ = listener.accept()
    sock.settimeout(10)
    received = b""
    sock.sendall(b"< hi >")
    element(sock)
    sock.sendall(b"< error could not open bus >")
    _, error = ecu.communicate(timeout=10)
    assert ecu.returncode == 1 and "could not open bus" in error, error
finally:
    ecu.kill()
print("ok")

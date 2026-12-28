"""Tests that need neither a server nor QEMU."""

from pathlib import Path

import pytest

import xcp_tools
from xcp_tools import A2l, decode, encode, sil

A2L_TEXT = """ASAP2_VERSION 1 71
/begin PROJECT P ""
  /begin MODULE M ""
    /begin MOD_COMMON "" BYTE_ORDER MSB_FIRST /end MOD_COMMON
    /begin IF_DATA XCP
      /begin DAQ DYNAMIC 0 2 0 OPTIMISATION_TYPE_DEFAULT ADDRESS_EXTENSION_FREE IDENTIFICATION_FIELD_TYPE_ABSOLUTE GRANULARITY_ODT_ENTRY_SIZE_DAQ_BYTE 0xF8 NO_OVERLOAD_INDICATION
        /begin EVENT "10ms" "10ms" 0 DAQ 0xFF 10 6 0 /end EVENT
      /end DAQ
    /end IF_DATA
    /begin RECORD_LAYOUT RL_ULONG FNC_VALUES 1 ULONG ROW_DIR DIRECT /end RECORD_LAYOUT
    /begin MEASUREMENT pot "pot" UWORD NO_COMPU_METHOD 0 0 0 4095
      ECU_ADDRESS 0x40008426
      /begin IF_DATA XCP /begin DAQ_EVENT FIXED_EVENT_LIST EVENT 0 /end DAQ_EVENT /end IF_DATA
    /end MEASUREMENT
    /begin CHARACTERISTIC rate "rate" VALUE 0x40000004 RL_ULONG 0 NO_COMPU_METHOD 0 4294967295
    /end CHARACTERISTIC
  /end MODULE
/end PROJECT
"""

LED_A2L = Path("/projects/DEVKIT-MPC5744P-Examples/examples/applications/"
               "LED_Blink_XCP_MPC5744P/LED_Blink_XCP_MPC5744P.a2l")


def test_codec_roundtrip():
    assert encode(1000, "ULONG") == b"\x00\x00\x03\xe8"
    assert decode(b"\x00\x00\x03\xe8", "ULONG") == 1000
    assert decode(b"\xe8\x03", "UWORD", big_endian=False) == 1000
    assert decode(encode([1.5, -2.0], "FLOAT32_IEEE"), "FLOAT32_IEEE") == [1.5, -2.0]
    assert encode(2.6, "UBYTE") == b"\x03"
    with pytest.raises(ValueError):
        decode(b"", "UWORD")


def test_a2l_parse():
    a = A2l(A2L_TEXT)
    assert a.big_endian
    assert a.events() == [{"name": "10ms", "channel": 0, "cycle": 10}]
    pot = a.get("pot")
    assert (pot["address"], pot["length"], pot["event_channel"]) == (0x40008426, 2, 0)
    assert not pot["writable"]
    assert a.get("rate")["writable"] and "rate" in a and "nope" not in a
    with pytest.raises(KeyError):
        a.get("nope")


def test_datatype_size():
    assert xcp_tools.datatype_size("FLOAT64_IEEE") == 8


def test_session_write_checks_limits():
    s = xcp_tools.Session.__new__(xcp_tools.Session)  # no client needed for the checks
    s.a2l, s.physical = A2l(A2L_TEXT), True

    class NoClient:
        connected = False

    s.client = NoClient()
    with pytest.raises(PermissionError):
        s.write("pot", 1)
    with pytest.raises(ValueError):
        s.write("rate", -1)


def test_connect_refused():
    with pytest.raises(xcp_tools.XcpException):
        xcp_tools.Client.tcp("127.0.0.1:1", timeout=0.2)


@pytest.mark.skipif(not LED_A2L.exists(), reason="LED_Blink_XCP_MPC5744P not checked out")
def test_led_blink_a2l():
    a = A2l.from_file(LED_A2L)
    assert {c["name"] for c in a.characteristics()} == {
        f"{c}_{k}" for c in ("red", "green", "blue") for k in ("rate", "enabled")}
    assert a.get("potentiometer")["datatype"] == "UWORD"


@pytest.mark.parametrize("can_if, target", [
    ("vcan0", ("vcan0", "127.0.0.1", 29537)),
    ("can1@pi", ("can1", "pi", 29537)),
    ("can1@pi:29536", ("can1", "pi", 29536)),
    ("can1@[::1]:29536", ("can1", "::1", 29536)),
    ("vcan0@vcan-rs (can://127.0.0.1:29637)", ("vcan0", "127.0.0.1", 29637)),
])
def test_sil_socketcand_target(can_if, target):
    assert sil._socketcand_target(can_if) == target

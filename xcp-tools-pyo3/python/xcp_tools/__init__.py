"""Talk to XCP servers from Python through the Rust XCP master of xcp-tooling.

>>> import xcp_tools
>>> a2l = xcp_tools.A2l.from_file("LED_Blink_XCP_MPC5744P.a2l")
>>> with xcp_tools.Session(xcp_tools.Client.socketcan("vcan0"), a2l) as s:
...     s.write("red_rate", 100)
...     s.read("red_led")
"""

from ._native import (
    A2l,
    Client,
    XcpException,
    XcpServerError,
    XcpTimeout,
    datatype_size,
)
from .codec import decode, encode
from .session import Session

__all__ = [
    "A2l",
    "Client",
    "Session",
    "XcpException",
    "XcpServerError",
    "XcpTimeout",
    "datatype_size",
    "decode",
    "encode",
]
__version__ = "0.1.0"

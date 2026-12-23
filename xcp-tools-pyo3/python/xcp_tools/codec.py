"""Convert between A2L datatypes and Python numbers."""

from __future__ import annotations

import struct
from typing import Sequence, Union

Number = Union[int, float]

# A2L datatype -> struct format character
_FORMATS = {
    "UBYTE": "B",
    "SBYTE": "b",
    "UWORD": "H",
    "SWORD": "h",
    "ULONG": "I",
    "SLONG": "i",
    "A_UINT64": "Q",
    "A_INT64": "q",
    "FLOAT16_IEEE": "e",
    "FLOAT32_IEEE": "f",
    "FLOAT64_IEEE": "d",
}


def _fmt(datatype: str, big_endian: bool, count: int = 1) -> str:
    try:
        ch = _FORMATS[datatype]
    except KeyError:
        raise ValueError(f"unsupported A2L datatype {datatype!r}") from None
    return (">" if big_endian else "<") + ch * count


def decode(data: bytes, datatype: str, big_endian: bool = True) -> Union[Number, list]:
    """Decode `data` as one value of `datatype`, or a list for an array."""
    size = struct.calcsize(_fmt(datatype, big_endian))
    count = len(data) // size
    if count == 0:
        raise ValueError(f"{len(data)} bytes are too few for {datatype}")
    values = struct.unpack(_fmt(datatype, big_endian, count), data[: count * size])
    return values[0] if count == 1 else list(values)


def encode(value: Union[Number, Sequence[Number]], datatype: str, big_endian: bool = True) -> bytes:
    """Encode a value (or a sequence, for an array) as `datatype`."""
    values = list(value) if isinstance(value, (list, tuple)) else [value]
    if _FORMATS.get(datatype, "f") not in "efd":
        values = [int(round(v)) if isinstance(v, float) else int(v) for v in values]
    return struct.pack(_fmt(datatype, big_endian, len(values)), *values)

"""Read, write and measure A2L objects by name over an XCP connection."""

from __future__ import annotations

import time
from typing import Any, Dict, Iterable, Iterator, List, Optional, Union

from ._native import A2l, Client
from .codec import Number, decode, encode


class Session:
    """An XCP connection plus the A2L file that describes the server.

    `client` is a `Client` (not yet connected); `a2l` an `A2l` or a path.
    Use it as a context manager, or call `connect()` and `close()`.
    """

    def __init__(self, client: Client, a2l: Union[A2l, str], physical: bool = True):
        self.client = client
        self.a2l = a2l if isinstance(a2l, A2l) else A2l.from_file(str(a2l))
        self.physical = physical
        self.info: Dict[str, Any] = {}

    # ------------------------------------------------------------ connection
    def connect(self) -> Dict[str, Any]:
        self.info = self.client.connect()
        return self.info

    def close(self) -> None:
        if self.client.connected:
            try:
                self.client.disconnect()
            except Exception:  # the server may be gone already
                pass

    def __enter__(self) -> "Session":
        self.connect()
        return self

    def __exit__(self, *exc: Any) -> None:
        self.close()

    @property
    def big_endian(self) -> bool:
        if self.client.connected:
            return self.client.big_endian
        return self.a2l.big_endian

    # ------------------------------------------------------------ conversion
    @staticmethod
    def _to_physical(obj: Dict[str, Any], raw: Any) -> Any:
        compu = obj.get("compu")
        if not compu:
            return raw
        if compu["vtab"]:
            return compu["vtab"].get(raw, raw) if not isinstance(raw, list) else raw
        f, o = compu["factor"], compu["offset"]
        if f == 1.0 and o == 0.0:
            return raw
        if isinstance(raw, list):
            return [r * f + o for r in raw]
        return raw * f + o

    @staticmethod
    def _to_raw(obj: Dict[str, Any], value: Any) -> Any:
        compu = obj.get("compu")
        if not compu or compu["vtab"]:
            return value
        f, o = compu["factor"], compu["offset"]
        if f == 1.0 and o == 0.0:
            return value
        if isinstance(value, (list, tuple)):
            return [(v - o) / f for v in value]
        return (value - o) / f

    def _decode(self, obj: Dict[str, Any], data: bytes, physical: Optional[bool]) -> Any:
        raw = decode(data, obj["datatype"], self.big_endian)
        if obj.get("bit_mask") is not None and isinstance(raw, int):
            mask = obj["bit_mask"]
            shift = (mask & -mask).bit_length() - 1
            raw = (raw & mask) >> shift
        use_phys = self.physical if physical is None else physical
        return self._to_physical(obj, raw) if use_phys else raw

    # ------------------------------------------------------------ access
    def describe(self, name: str) -> Dict[str, Any]:
        """The A2L description of `name` (dict)."""
        return self.a2l.get(name)

    def read(self, name: str, physical: Optional[bool] = None) -> Any:
        """Read a MEASUREMENT or CHARACTERISTIC by name (polling)."""
        obj = self.a2l.get(name)
        data = self.client.read_memory(obj["address"], obj["length"])
        return self._decode(obj, data, physical)

    def read_many(self, names: Iterable[str], physical: Optional[bool] = None) -> Dict[str, Any]:
        return {n: self.read(n, physical) for n in names}

    def write(self, name: str, value: Union[Number, List[Number]], physical: Optional[bool] = None,
              force: bool = False) -> None:
        """Write a CHARACTERISTIC by name (DOWNLOAD).

        Values outside the A2L limits raise `ValueError`; writing a
        MEASUREMENT needs `force=True`.
        """
        obj = self.a2l.get(name)
        if not obj["writable"] and not force:
            raise PermissionError(f"{name} is a MEASUREMENT; pass force=True to write it")
        use_phys = self.physical if physical is None else physical
        raw = self._to_raw(obj, value) if use_phys else value
        if obj.get("bit_mask") is not None:
            raise NotImplementedError("writing bit-masked objects is not supported")
        for v in raw if isinstance(raw, (list, tuple)) else [raw]:
            if not force and not (obj["lower"] <= v <= obj["upper"]):
                raise ValueError(f"{name}: {v} outside [{obj['lower']}, {obj['upper']}]")
        data = encode(raw, obj["datatype"], self.big_endian)
        if len(data) != obj["length"]:
            raise ValueError(f"{name}: {len(data)} bytes given, the object has {obj['length']}")
        self.client.write_memory(obj["address"], data)

    def __getitem__(self, name: str) -> Any:
        return self.read(name)

    def __setitem__(self, name: str, value: Any) -> None:
        self.write(name, value)

    # ------------------------------------------------------------ DAQ
    def stream(self, names: List[str], event: Union[str, int, None] = None, prescaler: int = 1,
               duration: Optional[float] = None, physical: Optional[bool] = None,
               ) -> Iterator[Dict[str, Any]]:
        """Measure `names` with DAQ and yield one dict per event cycle.

        Each dict has the decoded value of every signal and `"t"`, the server
        timestamp in seconds (or the host time if the server has none). The
        event defaults to each measurement's A2L event. Stops after
        `duration` seconds, or when the caller stops iterating.
        """
        objs = [self.a2l.get(n) for n in names]
        if isinstance(event, str):
            match = [e for e in self.a2l.events() if e["name"] == event]
            if not match:
                raise KeyError(f"no event {event!r} in the A2L file")
            event = match[0]["channel"]
        signals = []
        for o in objs:
            ch = event if event is not None else o.get("event_channel")
            if ch is None:
                raise ValueError(f"{o['name']} has no event; pass event=")
            signals.append((o["address"], o["length"], ch, prescaler))
        self.client.start_daq(signals)
        t0 = time.monotonic()
        row: Dict[str, Any] = {}
        try:
            while duration is None or time.monotonic() - t0 < duration:
                for idx, ts, data in self.client.poll_daq(0.05):
                    row[names[idx]] = self._decode(objs[idx], data, physical)
                    if len(row) == len(names):
                        row["t"] = ts if ts is not None else time.monotonic() - t0
                        yield row
                        row = {}
        finally:
            try:
                self.client.stop_daq()
            except Exception:
                pass

    def measure(self, names: List[str], duration: float, **kw: Any) -> List[Dict[str, Any]]:
        """`stream()` for `duration` seconds, collected in a list."""
        return list(self.stream(names, duration=duration, **kw))

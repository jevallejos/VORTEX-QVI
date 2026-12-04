#!/usr/bin/env python3
"""Pure-stdlib L2 event-gated funding-settlement recorder for VORTEX-QVI."""

import argparse
import asyncio
import base64
from datetime import datetime, timezone
import decimal
from decimal import Decimal
import gzip
import hashlib
import json
import os
from pathlib import Path
import secrets
import shutil
import signal
import socket
import ssl
import struct
import sys
import tempfile
import time
from typing import Any
import urllib.parse
import urllib.request

E8_SCALE = Decimal("100000000")
BPS_TO_E8 = Decimal("10000")
HOUR_MS = 3_600_000
WINDOW_PRE_MS = 360_000
WINDOW_POST_MS = 600_000
DISCOVERY_LEAD_MS = 420_000
CRIT_PRE_MS = 30_000
CRIT_POST_MS = 180_000
WS_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
GIB_BYTES = 1024**3
DEFAULT_MIN_FREE_DISK_GIB = 3.0
DEFAULT_MAX_TREATMENTS = 6
DEFAULT_BBO_QTY_THROTTLE_MS = 250
DISK_CHECK_INTERVAL_SEC = 15.0

REALTIME_MARKET_KINDS = frozenset(
    {
        "l2_snapshot",
        "l2_delta",
        "trade",
        "liquidation",
        "binance_book_ticker",
        "binance_agg_trade",
    }
)

BYBIT_REST_BASE = "https://api.bybit.com"
BYBIT_WS_URL = "wss://stream.bybit.com/v5/public/linear"
BINANCE_EXCHANGE_INFO_URL = "https://fapi.binance.com/fapi/v1/exchangeInfo"
BINANCE_WS_PUBLIC_BASE = "wss://fstream.binance.com/public/stream?streams="
BINANCE_WS_MARKET_BASE = "wss://fstream.binance.com/market/stream?streams="


def get_free_disk_gib(path: Path) -> float:
    """Return available disk space in GiB for the filesystem containing `path`."""
    probe = path.resolve()
    while not probe.exists() and probe != probe.parent:
        probe = probe.parent
    usage = shutil.disk_usage(probe)
    return usage.free / GIB_BYTES


def has_sufficient_disk(path: Path, min_free_disk_gib: float) -> tuple[bool, float]:
    """Check whether free disk space meets `min_free_disk_gib`."""
    free_gib = get_free_disk_gib(path)
    return free_gib >= min_free_disk_gib, free_gib


def decimal_str_to_e8(val: str) -> int:
    """Convert a decimal string to an exact E8 integer without float rounding."""
    text = str(val).strip()
    if not text:
        raise ValueError("empty decimal string")
    dec = Decimal(text)
    if not dec.is_finite():
        raise ValueError(f"non-finite decimal value: {val!r}")
    scaled = (dec * E8_SCALE).to_integral_value(rounding=decimal.ROUND_HALF_UP)
    return int(scaled)


def opt_decimal_str_to_e8(val: Any) -> int | None:
    """Convert an optional decimal string to E8 int or None when empty."""
    if val is None:
        return None
    text = str(val).strip()
    if not text:
        return None
    return decimal_str_to_e8(text)


def next_utc_hour_ms(now_ms: int | None = None) -> int:
    """Return the next top-of-hour UTC timestamp in milliseconds."""
    if now_ms is None:
        now_ms = int(time.time() * 1000)
    return ((now_ms // HOUR_MS) + 1) * HOUR_MS


def format_episode_meta(t_settle_ms: int) -> tuple[str, str]:
    """Return (episode_id, cluster_hour_utc) for a UTC timestamp in ms."""
    dt = datetime.fromtimestamp(t_settle_ms / 1000.0, tz=timezone.utc)
    return dt.strftime("%Y%m%d_%H%MZ"), dt.strftime("%Y-%m-%dT%H:%M:%SZ")


def encode_ws_frame(opcode: int, payload: bytes, masked: bool = True, fin: bool = True) -> bytes:
    """Encode a single RFC 6455 WebSocket frame."""
    first_byte = (0x80 if fin else 0x00) | (opcode & 0x0F)
    length = len(payload)
    mask_bit = 0x80 if masked else 0x00

    if length < 126:
        header = bytes([first_byte, mask_bit | length])
    elif length <= 0xFFFF:
        header = bytes([first_byte, mask_bit | 126]) + struct.pack("!H", length)
    else:
        header = bytes([first_byte, mask_bit | 127]) + struct.pack("!Q", length)

    if not masked:
        return header + payload

    mask_key = secrets.token_bytes(4)
    masked_payload = bytes(b ^ mask_key[i & 3] for i, b in enumerate(payload))
    return header + mask_key + masked_payload


def decode_ws_frame(buf: bytes) -> tuple[tuple[bool, int, bytes] | None, bytes]:
    """Decode one RFC 6455 WebSocket frame from buf, returning ((fin, opcode, payload), rest)."""
    buf_len = len(buf)
    if buf_len < 2:
        return None, buf

    b0 = buf[0]
    b1 = buf[1]
    fin = bool(b0 & 0x80)
    opcode = b0 & 0x0F
    is_masked = bool(b1 & 0x80)
    length = b1 & 0x7F
    idx = 2

    if length == 126:
        if buf_len < idx + 2:
            return None, buf
        (length,) = struct.unpack("!H", buf[idx : idx + 2])
        idx += 2
    elif length == 127:
        if buf_len < idx + 8:
            return None, buf
        (length,) = struct.unpack("!Q", buf[idx : idx + 8])
        idx += 8

    mask_key = b""
    if is_masked:
        if buf_len < idx + 4:
            return None, buf
        mask_key = buf[idx : idx + 4]
        idx += 4

    if buf_len < idx + length:
        return None, buf

    raw_payload = buf[idx : idx + length]
    if is_masked:
        payload = bytes(b ^ mask_key[i & 3] for i, b in enumerate(raw_payload))
    else:
        payload = bytes(raw_payload)
    return (fin, opcode, payload), bytes(buf[idx + length :])


class AsyncWebSocketClient:
    """Minimal RFC 6455 WebSocket client built solely on asyncio + ssl + stdlib."""

    def __init__(self, url: str, connect_timeout: float = 15.0) -> None:
        self.url = url
        self.connect_timeout = connect_timeout
        self._reader: asyncio.StreamReader | None = None
        self._writer: asyncio.StreamWriter | None = None
        self._write_lock = asyncio.Lock()
        self._rx_buf = bytearray()
        self._closed = False

    async def connect(self) -> None:
        parsed = urllib.parse.urlparse(self.url)
        scheme = parsed.scheme.lower()
        if scheme not in ("wss", "ws"):
            raise ValueError(f"unsupported WebSocket scheme: {scheme!r}")
        host = parsed.hostname
        if not host:
            raise ValueError(f"missing host in WebSocket URL: {self.url!r}")
        is_tls = scheme == "wss"
        port = parsed.port or (443 if is_tls else 80)
        path = parsed.path or "/"
        if parsed.query:
            path = f"{path}?{parsed.query}"

        ssl_ctx = ssl.create_default_context() if is_tls else None
        reader, writer = await asyncio.wait_for(
            asyncio.open_connection(host, port, ssl=ssl_ctx),
            timeout=self.connect_timeout,
        )
        sock = writer.get_extra_info("socket")
        if sock is not None:
            try:
                sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            except OSError:
                pass

        self._reader = reader
        self._writer = writer
        self._rx_buf.clear()
        self._closed = False

        ws_key = base64.b64encode(secrets.token_bytes(16)).decode("ascii")
        default_port = 443 if is_tls else 80
        host_header = host if port == default_port else f"{host}:{port}"
        req = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {host_header}\r\n"
            f"Upgrade: websocket\r\n"
            f"Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {ws_key}\r\n"
            f"Sec-WebSocket-Version: 13\r\n"
            f"User-Agent: VORTEX-QVI/1.0\r\n"
            f"\r\n"
        ).encode("ascii")

        writer.write(req)
        await asyncio.wait_for(writer.drain(), timeout=self.connect_timeout)

        raw_hdr = bytearray()
        while b"\r\n\r\n" not in raw_hdr:
            chunk = await asyncio.wait_for(reader.read(4096), timeout=self.connect_timeout)
            if not chunk:
                raise ConnectionError("EOF during WebSocket HTTP upgrade handshake")
            raw_hdr.extend(chunk)
            if len(raw_hdr) > 65536:
                raise ConnectionError("WebSocket handshake response headers exceed 64 KiB")

        sep_idx = raw_hdr.index(b"\r\n\r\n")
        header_bytes = bytes(raw_hdr[:sep_idx])
        extra = bytes(raw_hdr[sep_idx + 4 :])
        if extra:
            self._rx_buf.extend(extra)

        lines = header_bytes.decode("iso-8859-1").split("\r\n")
        if not lines or " 101" not in lines[0]:
            status = lines[0] if lines else "<empty>"
            raise ConnectionError(f"WebSocket handshake rejected: {status}")

        headers: dict[str, str] = {}
        for line in lines[1:]:
            if ":" in line:
                k, v = line.split(":", 1)
                headers[k.strip().lower()] = v.strip()

        expected_accept = base64.b64encode(
            hashlib.sha1((ws_key + WS_GUID).encode("ascii")).digest()
        ).decode("ascii")
        if headers.get("sec-websocket-accept") != expected_accept:
            raise ConnectionError("Sec-WebSocket-Accept validation failed")

    async def _send_raw(self, data: bytes) -> None:
        if self._writer is None or self._closed:
            raise ConnectionError("WebSocket is not connected")
        async with self._write_lock:
            self._writer.write(data)
            await self._writer.drain()

    async def send_text(self, text: str) -> None:
        await self._send_raw(encode_ws_frame(0x1, text.encode("utf-8"), masked=True))

    async def send_ping(self, payload: bytes = b"") -> None:
        await self._send_raw(encode_ws_frame(0x9, payload, masked=True))

    async def send_pong(self, payload: bytes = b"") -> None:
        await self._send_raw(encode_ws_frame(0xA, payload, masked=True))

    async def close(self) -> None:
        if self._closed:
            return
        self._closed = True
        writer = self._writer
        self._writer = None
        self._reader = None
        if writer is not None:
            try:
                async with self._write_lock:
                    writer.write(encode_ws_frame(0x8, b"\x03\xe8", masked=True))
                    await writer.drain()
            except Exception:
                pass
            try:
                writer.close()
                await writer.wait_closed()
            except Exception:
                pass

    async def _read_single_frame(self, timeout: float | None) -> tuple[bool, int, bytes] | None:
        if self._reader is None or self._closed:
            return None
        while True:
            frame, rest = decode_ws_frame(bytes(self._rx_buf))
            if frame is not None:
                self._rx_buf = bytearray(rest)
                return frame
            read_coro = self._reader.read(65536)
            chunk = await (asyncio.wait_for(read_coro, timeout=timeout) if timeout is not None else read_coro)
            if not chunk:
                return None
            self._rx_buf.extend(chunk)

    async def recv_text(self, timeout: float | None = None) -> str | None:
        """Receive next complete UTF-8 text message, auto-replying to pings."""
        frag_opcode: int | None = None
        frag_chunks: list[bytes] = []
        while True:
            frame = await self._read_single_frame(timeout)
            if frame is None:
                return None
            fin, opcode, payload = frame

            if opcode == 0x9:  # Ping
                await self.send_pong(payload)
                continue
            if opcode == 0xA:  # Pong
                continue
            if opcode == 0x8:  # Close
                await self.close()
                return None

            if opcode in (0x1, 0x2):
                if frag_opcode is not None:
                    raise ConnectionError("unexpected data frame during fragmented message")
                if fin:
                    return payload.decode("utf-8")
                frag_opcode = opcode
                frag_chunks = [payload]
            elif opcode == 0x0:
                if frag_opcode is None:
                    raise ConnectionError("unexpected continuation frame")
                frag_chunks.append(payload)
                if fin:
                    full = b"".join(frag_chunks)
                    frag_opcode = None
                    frag_chunks = []
                    return full.decode("utf-8")
            else:
                raise ConnectionError(f"unsupported WebSocket opcode: {opcode}")


def http_get_json(url: str, timeout: float = 15.0) -> dict[str, Any]:
    """Perform a synchronous HTTP GET and parse JSON response."""
    req = urllib.request.Request(
        url,
        headers={
            "User-Agent": "VORTEX-QVI/1.0",
            "Accept": "application/json",
        },
    )
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        raw = resp.read().decode("utf-8")
    data = json.loads(raw)
    if not isinstance(data, dict):
        raise ValueError(f"expected JSON object from {url}")
    return data


def fetch_bybit_tickers() -> list[dict[str, Any]]:
    payload = http_get_json(f"{BYBIT_REST_BASE}/v5/market/tickers?category=linear")
    if payload.get("retCode") != 0:
        raise RuntimeError(f"Bybit tickers error: {payload.get('retMsg')}")
    return list(payload.get("result", {}).get("list", []))


def fetch_bybit_instruments() -> list[dict[str, Any]]:
    items: list[dict[str, Any]] = []
    cursor = ""
    while True:
        qs = "category=linear&limit=1000"
        if cursor:
            qs += f"&cursor={urllib.parse.quote(cursor)}"
        payload = http_get_json(f"{BYBIT_REST_BASE}/v5/market/instruments-info?{qs}")
        if payload.get("retCode") != 0:
            raise RuntimeError(f"Bybit instruments error: {payload.get('retMsg')}")
        res = payload.get("result", {})
        items.extend(res.get("list", []))
        next_cursor = str(res.get("nextPageCursor") or "").strip()
        if not next_cursor or next_cursor == cursor:
            break
        cursor = next_cursor
    return items


def fetch_binance_active_symbols() -> set[str]:
    try:
        payload = http_get_json(BINANCE_EXCHANGE_INFO_URL, timeout=10.0)
        out: set[str] = set()
        for sym_info in payload.get("symbols", []):
            sym = str(sym_info.get("symbol") or "").upper()
            status = str(sym_info.get("status") or "")
            ctype = str(sym_info.get("contractType") or "PERPETUAL")
            if sym and status == "TRADING" and ctype == "PERPETUAL":
                out.add(sym)
        return out
    except Exception as exc:
        print(f"[warn] Binance exchangeInfo probe failed: {exc}", file=sys.stderr)
        return set()


def _normalize_tickers(tickers: list[dict[str, Any]] | dict[str, Any]) -> list[dict[str, Any]]:
    if isinstance(tickers, list):
        return tickers
    if isinstance(tickers, dict):
        if "result" in tickers and isinstance(tickers["result"], dict):
            return list(tickers["result"].get("list", []))
        if "list" in tickers and isinstance(tickers["list"], list):
            return list(tickers["list"])
        return list(tickers.values())
    raise TypeError("tickers must be a list or dict")


def _normalize_instruments(
    instruments: list[dict[str, Any]] | dict[str, Any],
) -> dict[str, dict[str, Any]]:
    if isinstance(instruments, dict):
        if "result" in instruments and isinstance(instruments["result"], dict):
            raw_list = instruments["result"].get("list", [])
            return {str(x["symbol"]): x for x in raw_list if isinstance(x, dict) and "symbol" in x}
        if "list" in instruments and isinstance(instruments["list"], list):
            return {str(x["symbol"]): x for x in instruments["list"] if isinstance(x, dict) and "symbol" in x}
        return {str(k): v for k, v in instruments.items() if isinstance(v, dict)}
    if isinstance(instruments, list):
        return {str(x["symbol"]): x for x in instruments if isinstance(x, dict) and "symbol" in x}
    raise TypeError("instruments must be a list or dict")


def _parse_funding_interval_hours(inst: dict[str, Any]) -> int:
    raw_mins = inst.get("fundingInterval")
    if raw_mins is not None and str(raw_mins).strip() != "":
        mins = int(raw_mins)
        return max(1, mins // 60) if mins >= 60 else 1
    raw_hrs = inst.get("fundingIntervalHour")
    if raw_hrs is not None and str(raw_hrs).strip() != "":
        return max(1, int(raw_hrs))
    return 8


def select_episode_symbols(
    tickers: list[dict[str, Any]] | dict[str, Any],
    instruments: list[dict[str, Any]] | dict[str, Any],
    next_hour_ms: int,
    fr_threshold_e8: int = 120_000,
    control_max_e8: int = 10_000,
    max_controls: int = 2,
    max_treatments: int = DEFAULT_MAX_TREATMENTS,
) -> list[dict[str, Any]]:
    """Select treatment, BTC anchor, and control symbols for an episode."""
    ticker_list = _normalize_tickers(tickers)
    inst_map = _normalize_instruments(instruments)

    treatments: list[tuple[int, Decimal, str, dict[str, Any]]] = []
    controls_pool: list[tuple[Decimal, int, str, dict[str, Any]]] = []
    btc_entry: dict[str, Any] | None = None

    for tk in ticker_list:
        sym = str(tk.get("symbol") or "").strip().upper()
        if not sym or not sym.endswith("USDT"):
            continue

        inst = inst_map.get(sym, {})
        ctype = inst.get("contractType")
        if ctype is not None and str(ctype) != "LinearPerpetual":
            continue
        status = inst.get("status")
        if status is not None and str(status) != "Trading":
            continue

        fr_raw = tk.get("fundingRate")
        nft_raw = tk.get("nextFundingTime")
        if fr_raw is None or str(fr_raw).strip() == "":
            continue
        if nft_raw is None or str(nft_raw).strip() == "":
            continue

        try:
            fr_e8 = decimal_str_to_e8(str(fr_raw))
            predicted_fr = float(Decimal(str(fr_raw).strip()))
            nft_ms = int(nft_raw)
        except (ValueError, decimal.InvalidOperation):
            continue

        mark_e8 = opt_decimal_str_to_e8(tk.get("markPrice"))
        interval_hours = _parse_funding_interval_hours(inst)
        settling_now = abs(nft_ms - next_hour_ms) <= 1000

        entry = {
            "symbol": sym,
            "funding_interval_hours": interval_hours,
            "predicted_fr": predicted_fr,
            "predicted_fr_e8": fr_e8,
            "settled_fr": None,
            "settled_fr_e8": None,
            "mark_price_settle_e8": mark_e8,
            "is_control": False,
            "is_anchor_btc": sym == "BTCUSDT",
            "l2_corrupted": False,
            "l2_gap_count": 0,
            "has_binance_oracle": False,
        }

        if sym == "BTCUSDT":
            btc_entry = entry
            continue

        if not settling_now:
            continue

        turnover_raw = tk.get("turnover24h")
        try:
            turnover = Decimal(str(turnover_raw)) if turnover_raw not in (None, "") else Decimal("0")
        except decimal.InvalidOperation:
            turnover = Decimal("0")

        abs_fr = abs(fr_e8)
        if abs_fr >= fr_threshold_e8:
            treatments.append((abs_fr, turnover, sym, entry))
        elif abs_fr <= control_max_e8:
            entry["is_control"] = True
            controls_pool.append((-turnover, abs_fr, sym, entry))

    treatments.sort(key=lambda item: (-item[0], -item[1], item[2]))
    controls_pool.sort(key=lambda item: (item[0], item[1], item[2]))

    selected: list[dict[str, Any]] = [item[3] for item in treatments[: max(0, max_treatments)]]
    if btc_entry is not None:
        selected.append(btc_entry)
    for item in controls_pool[: max(0, max_controls)]:
        selected.append(item[3])
    return selected


class L2ContinuityTracker:
    """Tracks Bybit L2 Top-50 book continuity inside the critical window."""

    def __init__(self, crit_start_ms: int, crit_end_ms: int) -> None:
        self.crit_start_ms = crit_start_ms
        self.crit_end_ms = crit_end_ms
        self.bids: dict[int, int] = {}
        self.asks: dict[int, int] = {}
        self.last_u: int | None = None
        self.last_seq: int | None = None
        self.corrupted = False
        self.gap_count = 0

    def _in_critical(self, ts_ms: int) -> bool:
        return self.crit_start_ms <= ts_ms <= self.crit_end_ms

    def _is_crossed(self) -> bool:
        if not self.bids or not self.asks:
            return False
        return max(self.bids) >= min(self.asks)

    def on_snapshot(self, seq: int, u: int, bids: list[list[int]], asks: list[list[int]], ts_ms: int) -> None:
        self.bids = {p: q for p, q in bids if q > 0}
        self.asks = {p: q for p, q in asks if q > 0}
        self.last_u = u
        self.last_seq = seq
        if self._in_critical(ts_ms) and self._is_crossed():
            self.corrupted = True
            self.gap_count += 1

    def on_delta(self, seq: int, u: int, bids: list[list[int]], asks: list[list[int]], ts_ms: int) -> None:
        in_crit = self._in_critical(ts_ms)
        if self.last_u is None:
            if in_crit:
                self.corrupted = True
                self.gap_count += 1
        elif u != self.last_u + 1 or (self.last_seq is not None and seq < self.last_seq):
            if in_crit:
                self.corrupted = True
                self.gap_count += 1

        for p, q in bids:
            if q <= 0:
                self.bids.pop(p, None)
            else:
                self.bids[p] = q
        for p, q in asks:
            if q <= 0:
                self.asks.pop(p, None)
            else:
                self.asks[p] = q

        self.last_u = u
        self.last_seq = seq
        if in_crit and self._is_crossed():
            self.corrupted = True
            self.gap_count += 1


class EpisodeRecorder:
    """Streams live Bybit + Binance feeds into gzipped JSONL v1 and builds manifest.json."""

    def __init__(
        self,
        out_dir: Path,
        episode_id: str,
        cluster_hour_utc: str,
        t_settle_ms: int,
        window_start_ms: int,
        window_end_ms: int,
        symbols_meta: list[dict[str, Any]],
        is_smoke: bool = False,
        min_free_disk_gib: float = DEFAULT_MIN_FREE_DISK_GIB,
        bbo_qty_throttle_ms: int = DEFAULT_BBO_QTY_THROTTLE_MS,
    ) -> None:
        self.episode_dir = out_dir / episode_id
        self.episode_dir.mkdir(parents=True, exist_ok=True)
        self.tape_filename = "events.jsonl.gz"
        self.tape_path = self.episode_dir / self.tape_filename
        self.manifest_path = self.episode_dir / "manifest.json"
        self.episode_id = episode_id
        self.cluster_hour_utc = cluster_hour_utc
        self.t_settle_ms = t_settle_ms
        self.window_start_ms = window_start_ms
        self.window_end_ms = window_end_ms
        self.symbols_meta = symbols_meta
        self.is_smoke = is_smoke
        self.min_free_disk_gib = min_free_disk_gib
        self.bbo_qty_throttle_ms = max(0, bbo_qty_throttle_ms)
        self.aborted_low_disk = False
        self._last_disk_check_mono = time.monotonic()

        self.symbols = [m["symbol"] for m in symbols_meta]
        self.meta_by_sym = {m["symbol"]: m for m in symbols_meta}
        self.l2_trackers = {
            sym: L2ContinuityTracker(t_settle_ms - CRIT_PRE_MS, t_settle_ms + CRIT_POST_MS)
            for sym in self.symbols
        }
        self.mark_before_settle: dict[str, tuple[int, int]] = {}
        self.mark_after_settle: dict[str, tuple[int, int]] = {}
        self._last_bbo_state: dict[str, tuple[int, int, int]] = {}

        self.last_recv_ns = 0
        self.event_count = 0
        self.max_clock_skew_ms = 0
        self._gz_file: gzip.GzipFile | None = None
        self._stop_event = asyncio.Event()

    def request_stop(self) -> None:
        self._stop_event.set()

    def _check_disk_guard(self, force: bool = False) -> bool:
        if self.min_free_disk_gib <= 0.0 or self.aborted_low_disk:
            return not self.aborted_low_disk
        now_mono = time.monotonic()
        if not force and (now_mono - self._last_disk_check_mono) < DISK_CHECK_INTERVAL_SEC:
            return True
        self._last_disk_check_mono = now_mono
        ok, free_gib = has_sufficient_disk(self.episode_dir, self.min_free_disk_gib)
        if not ok:
            self.aborted_low_disk = True
            print(
                f"[warn] {self.episode_id}: free disk {free_gib:.3f} GiB < {self.min_free_disk_gib:.3f} GiB; "
                "closing episode cleanly",
                file=sys.stderr,
            )
            self._stop_event.set()
            return False
        return True

    def _next_recv_ns(self) -> int:
        self.last_recv_ns = max(self.last_recv_ns + 1, time.time_ns())
        return self.last_recv_ns

    def emit_event(self, exch_ms: int, venue: str, symbol: str, kind: str, payload: dict[str, Any]) -> None:
        if self._gz_file is None or self.aborted_low_disk:
            return
        recv_ns = self._next_recv_ns()
        if exch_ms > 0 and kind in REALTIME_MARKET_KINDS:
            skew_ms = abs((recv_ns // 1_000_000) - exch_ms)
            if skew_ms > self.max_clock_skew_ms:
                self.max_clock_skew_ms = skew_ms
        record = {
            "v": 1,
            "recv_ns": recv_ns,
            "exch_ms": exch_ms,
            "venue": venue,
            "symbol": symbol,
            "kind": kind,
            "payload": payload,
        }
        line = json.dumps(record, separators=(",", ":"), ensure_ascii=False) + "\n"
        self._gz_file.write(line.encode("utf-8"))
        self.event_count += 1
        if self.event_count % 1000 == 0:
            self._gz_file.flush()
            self._check_disk_guard()

    def _handle_bybit_message(self, raw_text: str) -> None:
        msg = json.loads(raw_text)
        if not isinstance(msg, dict):
            return
        topic = str(msg.get("topic") or "")
        if not topic:
            return
        data = msg.get("data")
        if data is None:
            return
        msg_ts = int(msg.get("ts") or msg.get("cts") or 0)

        if topic.startswith("orderbook.50."):
            sym = topic.split(".", 2)[2]
            if not isinstance(data, dict) or sym not in self.l2_trackers:
                return
            kind = "l2_snapshot" if msg.get("type") == "snapshot" else "l2_delta"
            seq = int(data.get("seq") or 0)
            u = int(data.get("u") or 0)
            bids = [[decimal_str_to_e8(p), decimal_str_to_e8(q)] for p, q in data.get("b", [])]
            asks = [[decimal_str_to_e8(p), decimal_str_to_e8(q)] for p, q in data.get("a", [])]
            ts_ms = msg_ts if msg_ts > 0 else (time.time_ns() // 1_000_000)
            tracker = self.l2_trackers[sym]
            if kind == "l2_snapshot":
                tracker.on_snapshot(seq, u, bids, asks, ts_ms)
            else:
                tracker.on_delta(seq, u, bids, asks, ts_ms)
            self.emit_event(msg_ts, "bybit", sym, kind, {"seq": seq, "u": u, "bids": bids, "asks": asks})
            return

        if topic.startswith("publicTrade."):
            sym_fallback = topic.split(".", 1)[1]
            items = data if isinstance(data, list) else [data]
            for item in items:
                if not isinstance(item, dict):
                    continue
                sym = str(item.get("s") or sym_fallback)
                exch_ms = int(item.get("T") or msg_ts)
                side_raw = str(item.get("S") or "").strip().lower()
                side = "buy" if side_raw == "buy" else "sell"
                payload = {
                    "price_e8": decimal_str_to_e8(item["p"]),
                    "qty_e8": decimal_str_to_e8(item["v"]),
                    "side": side,
                    "trade_id": str(item["i"]),
                }
                self.emit_event(exch_ms, "bybit", sym, "trade", payload)
            return

        if topic.startswith("tickers."):
            sym_fallback = topic.split(".", 1)[1]
            if not isinstance(data, dict):
                return
            sym = str(data.get("symbol") or sym_fallback)
            mark_e8 = opt_decimal_str_to_e8(data.get("markPrice"))
            index_e8 = opt_decimal_str_to_e8(data.get("indexPrice"))
            fr_e8 = opt_decimal_str_to_e8(data.get("fundingRate"))
            nft_raw = data.get("nextFundingTime")
            nft_ms = int(nft_raw) if nft_raw not in (None, "") else None
            oi_e8 = opt_decimal_str_to_e8(data.get("openInterest"))
            if all(v is None for v in (mark_e8, index_e8, fr_e8, nft_ms, oi_e8)):
                return
            if mark_e8 is not None and msg_ts > 0:
                if msg_ts <= self.t_settle_ms:
                    prev = self.mark_before_settle.get(sym)
                    if prev is None or msg_ts >= prev[0]:
                        self.mark_before_settle[sym] = (msg_ts, mark_e8)
                else:
                    prev_after = self.mark_after_settle.get(sym)
                    if prev_after is None or msg_ts < prev_after[0]:
                        self.mark_after_settle[sym] = (msg_ts, mark_e8)
            payload = {
                "mark_price_e8": mark_e8,
                "index_price_e8": index_e8,
                "funding_rate_e8": fr_e8,
                "next_funding_time_ms": nft_ms,
                "open_interest_e8": oi_e8,
            }
            self.emit_event(msg_ts, "bybit", sym, "ticker", payload)
            return

        if topic.startswith("allLiquidation."):
            sym_fallback = topic.split(".", 1)[1]
            items = data if isinstance(data, list) else [data]
            for item in items:
                if not isinstance(item, dict):
                    continue
                p_raw = item.get("p") or item.get("price")
                q_raw = item.get("v") or item.get("size")
                s_raw = str(item.get("S") or item.get("side") or "").strip().lower()
                if p_raw in (None, "") or q_raw in (None, ""):
                    continue
                sym = str(item.get("s") or item.get("symbol") or sym_fallback)
                exch_ms = int(item.get("T") or item.get("updatedTime") or msg_ts)
                side = "buy" if s_raw == "buy" else "sell"
                payload = {
                    "price_e8": decimal_str_to_e8(str(p_raw)),
                    "qty_e8": decimal_str_to_e8(str(q_raw)),
                    "side": side,
                }
                self.emit_event(exch_ms, "bybit", sym, "liquidation", payload)

    def _handle_binance_message(self, raw_text: str) -> None:
        msg = json.loads(raw_text)
        if not isinstance(msg, dict):
            return
        stream = str(msg.get("stream") or "")
        data = msg.get("data")
        if not isinstance(data, dict) or "@" not in stream:
            return
        stream_sym, channel = stream.split("@", 1)
        sym = str(data.get("s") or stream_sym).upper()
        exch_ms = int(data.get("T") or data.get("E") or 0)

        if channel == "bookTicker":
            bid_price_e8 = decimal_str_to_e8(data["b"])
            ask_price_e8 = decimal_str_to_e8(data["a"])
            if self.bbo_qty_throttle_ms > 0:
                ts_ms = exch_ms if exch_ms > 0 else (time.time_ns() // 1_000_000)
                prev_bbo = self._last_bbo_state.get(sym)
                if prev_bbo is not None:
                    prev_bid, prev_ask, prev_ts_ms = prev_bbo
                    if (
                        bid_price_e8 == prev_bid
                        and ask_price_e8 == prev_ask
                        and (ts_ms - prev_ts_ms) < self.bbo_qty_throttle_ms
                    ):
                        return
                self._last_bbo_state[sym] = (bid_price_e8, ask_price_e8, ts_ms)
            payload = {
                "bid_price_e8": bid_price_e8,
                "bid_qty_e8": decimal_str_to_e8(data["B"]),
                "ask_price_e8": ask_price_e8,
                "ask_qty_e8": decimal_str_to_e8(data["A"]),
                "update_id": int(data["u"]),
            }
            self.emit_event(exch_ms, "binance", sym, "binance_book_ticker", payload)
        elif channel == "aggTrade":
            side = "sell" if bool(data["m"]) else "buy"
            payload = {
                "price_e8": decimal_str_to_e8(data["p"]),
                "qty_e8": decimal_str_to_e8(data["q"]),
                "side": side,
                "agg_id": int(data["a"]),
            }
            self.emit_event(exch_ms, "binance", sym, "binance_agg_trade", payload)

    async def _run_bybit_ws(self) -> None:
        topics: list[str] = []
        for sym in self.symbols:
            topics.extend(
                [
                    f"orderbook.50.{sym}",
                    f"publicTrade.{sym}",
                    f"tickers.{sym}",
                    f"allLiquidation.{sym}",
                ]
            )
        backoff = 1.0
        while not self._stop_event.is_set():
            client = AsyncWebSocketClient(BYBIT_WS_URL)
            ping_task: asyncio.Task[None] | None = None
            try:
                await client.connect()
                for i in range(0, len(topics), 10):
                    batch = topics[i : i + 10]
                    await client.send_text(json.dumps({"op": "subscribe", "args": batch}, separators=(",", ":")))
                backoff = 1.0

                async def _bybit_heartbeat() -> None:
                    while not self._stop_event.is_set():
                        await asyncio.sleep(20.0)
                        if self._stop_event.is_set():
                            break
                        await client.send_text('{"op":"ping"}')

                ping_task = asyncio.create_task(_bybit_heartbeat())
                while not self._stop_event.is_set():
                    try:
                        text = await client.recv_text(timeout=2.0)
                    except (TimeoutError, asyncio.TimeoutError):
                        continue
                    if text is None:
                        break
                    self._handle_bybit_message(text)
            except asyncio.CancelledError:
                raise
            except Exception as exc:
                if not self._stop_event.is_set():
                    print(f"[warn] Bybit WS error: {exc}", file=sys.stderr)
            finally:
                if ping_task is not None:
                    ping_task.cancel()
                    try:
                        await ping_task
                    except BaseException:
                        pass
                await client.close()

            if not self._stop_event.is_set():
                await asyncio.sleep(backoff)
                backoff = min(backoff * 2.0, 5.0)

    async def _run_binance_stream_loop(self, ws_url: str, label: str) -> None:
        backoff = 1.0
        while not self._stop_event.is_set():
            client = AsyncWebSocketClient(ws_url)
            try:
                await client.connect()
                backoff = 1.0
                while not self._stop_event.is_set():
                    try:
                        text = await client.recv_text(timeout=2.0)
                    except (TimeoutError, asyncio.TimeoutError):
                        continue
                    if text is None:
                        break
                    self._handle_binance_message(text)
            except asyncio.CancelledError:
                raise
            except Exception as exc:
                if not self._stop_event.is_set():
                    print(f"[warn] Binance {label} WS error: {exc}", file=sys.stderr)
            finally:
                await client.close()

            if not self._stop_event.is_set():
                await asyncio.sleep(backoff)
                backoff = min(backoff * 2.0, 5.0)

    async def _run_binance_bbo_ws(self, binance_symbols: list[str]) -> None:
        if not binance_symbols:
            return
        ws_url = BINANCE_WS_PUBLIC_BASE + "/".join(
            f"{sym.lower()}@bookTicker" for sym in binance_symbols
        )
        await self._run_binance_stream_loop(ws_url, "bookTicker")

    async def _run_binance_agg_ws(self, binance_symbols: list[str]) -> None:
        if not binance_symbols:
            return
        ws_url = BINANCE_WS_MARKET_BASE + "/".join(
            f"{sym.lower()}@aggTrade" for sym in binance_symbols
        )
        await self._run_binance_stream_loop(ws_url, "aggTrade")

    async def _timer_stop(self) -> None:
        while not self._stop_event.is_set():
            if not self._check_disk_guard():
                break
            rem_ms = self.window_end_ms - int(time.time() * 1000)
            if rem_ms <= 0:
                self._stop_event.set()
                break
            await asyncio.sleep(min(rem_ms / 1000.0, 1.0))

    def _reconcile_settled_funding(self) -> None:
        if self.is_smoke:
            return
        end_ms = self.t_settle_ms + 60_000
        for meta in self.symbols_meta:
            sym = meta["symbol"]
            url = (
                f"{BYBIT_REST_BASE}/v5/market/funding/history"
                f"?category=linear&symbol={urllib.parse.quote(sym)}&endTime={end_ms}&limit=10"
            )
            matched_fr: str | None = None
            for attempt in range(3):
                try:
                    resp = http_get_json(url, timeout=10.0)
                    if resp.get("retCode") == 0:
                        for item in resp.get("result", {}).get("list", []):
                            ts_raw = item.get("fundingRateTimestamp")
                            if ts_raw is None:
                                continue
                            if abs(int(ts_raw) - self.t_settle_ms) <= 2000:
                                matched_fr = str(item.get("fundingRate") or "").strip()
                                break
                    if matched_fr:
                        break
                except Exception as exc:
                    print(f"[warn] funding/history reconcile failed for {sym}: {exc}", file=sys.stderr)
                if attempt < 2:
                    time.sleep(5.0)

            if matched_fr:
                try:
                    meta["settled_fr_e8"] = decimal_str_to_e8(matched_fr)
                    meta["settled_fr"] = float(Decimal(matched_fr))
                except (ValueError, decimal.InvalidOperation):
                    meta["settled_fr"] = None
                    meta["settled_fr_e8"] = None
            else:
                meta["settled_fr"] = None
                meta["settled_fr_e8"] = None

    def _finalize_manifest(self) -> dict[str, Any]:
        for meta in self.symbols_meta:
            sym = meta["symbol"]
            tracker = self.l2_trackers[sym]
            meta["l2_corrupted"] = tracker.corrupted
            meta["l2_gap_count"] = tracker.gap_count
            if sym in self.mark_before_settle:
                meta["mark_price_settle_e8"] = self.mark_before_settle[sym][1]
            elif sym in self.mark_after_settle:
                meta["mark_price_settle_e8"] = self.mark_after_settle[sym][1]

        sha = hashlib.sha256()
        with open(self.tape_path, "rb") as fh:
            while True:
                chunk = fh.read(1024 * 1024)
                if not chunk:
                    break
                sha.update(chunk)

        manifest = {
            "schema_version": 1,
            "episode_id": self.episode_id,
            "cluster_hour_utc": self.cluster_hour_utc,
            "t_settle_ms": self.t_settle_ms,
            "window_start_ms": self.window_start_ms,
            "window_end_ms": self.window_end_ms,
            "tape_file": self.tape_filename,
            "sha256": sha.hexdigest(),
            "event_count": self.event_count,
            "max_clock_skew_ms": self.max_clock_skew_ms,
            "symbols": self.symbols_meta,
        }

        tmp_fd, tmp_name = tempfile.mkstemp(
            prefix=".manifest_", suffix=".tmp", dir=str(self.episode_dir)
        )
        try:
            with os.fdopen(tmp_fd, "w", encoding="utf-8", newline="\n") as tfh:
                tfh.write(json.dumps(manifest, indent=2) + "\n")
                tfh.flush()
                os.fsync(tfh.fileno())
            os.replace(tmp_name, self.manifest_path)
        except Exception:
            try:
                os.unlink(tmp_name)
            except OSError:
                pass
            raise
        return manifest

    async def record(self, binance_symbols: list[str]) -> dict[str, Any]:
        self._gz_file = gzip.open(self.tape_path, "wb", compresslevel=6)
        tasks: list[asyncio.Task[None]] = []
        try:
            tasks.append(asyncio.create_task(self._run_bybit_ws()))
            if binance_symbols:
                tasks.append(asyncio.create_task(self._run_binance_bbo_ws(binance_symbols)))
                tasks.append(asyncio.create_task(self._run_binance_agg_ws(binance_symbols)))
            tasks.append(asyncio.create_task(self._timer_stop()))
            await self._stop_event.wait()
        finally:
            self._stop_event.set()
            for t in tasks:
                t.cancel()
            for t in tasks:
                try:
                    await t
                except BaseException:
                    pass
            if self._gz_file is not None:
                self._gz_file.flush()
                self._gz_file.close()
                self._gz_file = None

        await asyncio.to_thread(self._reconcile_settled_funding)
        return await asyncio.to_thread(self._finalize_manifest)


def run_discovery(
    fr_threshold_bps: float,
    mock_discovery_json: Path | None,
    max_treatments: int = DEFAULT_MAX_TREATMENTS,
) -> tuple[int, list[dict[str, Any]]]:
    fr_threshold_e8 = int(
        (Decimal(str(fr_threshold_bps)) * BPS_TO_E8).to_integral_value(rounding=decimal.ROUND_HALF_UP)
    )
    if mock_discovery_json is not None:
        raw = json.loads(mock_discovery_json.read_text(encoding="utf-8"))
        next_hour_ms = int(raw.get("next_hour_ms") or next_utc_hour_ms())
        tickers = raw["tickers"]
        instruments = raw["instruments"]
    else:
        next_hour_ms = next_utc_hour_ms()
        tickers = fetch_bybit_tickers()
        instruments = fetch_bybit_instruments()

    selected = select_episode_symbols(
        tickers=tickers,
        instruments=instruments,
        next_hour_ms=next_hour_ms,
        fr_threshold_e8=fr_threshold_e8,
        max_treatments=max_treatments,
    )
    return next_hour_ms, selected


def _has_treatment(selected: list[dict[str, Any]]) -> bool:
    return any(not m["is_control"] and not m["is_anchor_btc"] for m in selected)


async def _sleep_until_ms(target_ms: int, stop_flag: list[bool]) -> None:
    while not stop_flag[0]:
        rem_ms = target_ms - int(time.time() * 1000)
        if rem_ms <= 0:
            return
        await asyncio.sleep(min(rem_ms / 1000.0, 2.0))


async def _record_episode_async(
    out_dir: Path,
    t_settle_ms: int,
    window_start_ms: int,
    window_end_ms: int,
    episode_id: str,
    cluster_hour_utc: str,
    selected: list[dict[str, Any]],
    is_smoke: bool,
    stop_flag: list[bool],
    min_free_disk_gib: float = DEFAULT_MIN_FREE_DISK_GIB,
    bbo_qty_throttle_ms: int = DEFAULT_BBO_QTY_THROTTLE_MS,
) -> dict[str, Any]:
    binance_active = await asyncio.to_thread(fetch_binance_active_symbols)
    binance_syms: list[str] = []
    for meta in selected:
        has_bin = meta["symbol"] in binance_active
        meta["has_binance_oracle"] = has_bin
        if has_bin:
            binance_syms.append(meta["symbol"])

    if not is_smoke:
        await _sleep_until_ms(window_start_ms, stop_flag)

    ok_disk, free_gib = has_sufficient_disk(out_dir, min_free_disk_gib)
    if not ok_disk:
        return {
            "recorded": False,
            "reason": "insufficient_disk_space",
            "episode_id": episode_id,
            "free_gib": round(free_gib, 3),
            "min_free_disk_gib": min_free_disk_gib,
        }

    recorder = EpisodeRecorder(
        out_dir=out_dir,
        episode_id=episode_id,
        cluster_hour_utc=cluster_hour_utc,
        t_settle_ms=t_settle_ms,
        window_start_ms=window_start_ms,
        window_end_ms=window_end_ms,
        symbols_meta=selected,
        is_smoke=is_smoke,
        min_free_disk_gib=min_free_disk_gib,
        bbo_qty_throttle_ms=bbo_qty_throttle_ms,
    )
    if stop_flag[0]:
        recorder.request_stop()

    loop = asyncio.get_running_loop()
    for sig_name in ("SIGINT", "SIGTERM"):
        sig = getattr(signal, sig_name, None)
        if sig is not None:
            try:
                loop.add_signal_handler(sig, recorder.request_stop)
            except (NotImplementedError, RuntimeError):
                pass

    return await recorder.record(binance_syms)


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="VORTEX-QVI L2 Event-Gated Funding Recorder")
    parser.add_argument("--out-dir", type=Path, default=Path("./tapes"), help="Output tapes root directory")
    parser.add_argument("--fr-threshold-bps", type=float, default=12.0, help="Treatment threshold in bps")
    parser.add_argument(
        "--min-free-disk-gib",
        type=float,
        default=DEFAULT_MIN_FREE_DISK_GIB,
        help="Minimum free disk space in GiB required before and during recording (default 3.0)",
    )
    parser.add_argument(
        "--max-treatments",
        type=int,
        default=DEFAULT_MAX_TREATMENTS,
        help="Maximum treatment symbols per episode ordered by |fr| desc, turnover desc (default 6)",
    )
    parser.add_argument(
        "--bbo-qty-throttle-ms",
        type=int,
        default=DEFAULT_BBO_QTY_THROTTLE_MS,
        help="Min interval in ms for same-price binance_book_ticker qty heartbeats (0 = no filter, default 250)",
    )
    parser.add_argument("--dry-run-discovery", action="store_true", help="Discover symbols and print JSON")
    parser.add_argument("--mock-discovery-json", type=Path, default=None, help="Offline discovery fixture")
    parser.add_argument("--smoke-seconds", type=int, default=None, help="Short live smoke test duration (s)")
    parser.add_argument("--daemon", action="store_true", help="Continuous UTC-hour event-gated loop")
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_arg_parser().parse_args(argv)
    if args.min_free_disk_gib < 0.0:
        print("error: --min-free-disk-gib must be >= 0", file=sys.stderr)
        return 1
    if args.max_treatments < 0:
        print("error: --max-treatments must be >= 0", file=sys.stderr)
        return 1
    if args.bbo_qty_throttle_ms < 0:
        print("error: --bbo-qty-throttle-ms must be >= 0", file=sys.stderr)
        return 1

    if args.dry_run_discovery:
        next_hour_ms, selected = run_discovery(
            args.fr_threshold_bps, args.mock_discovery_json, max_treatments=args.max_treatments
        )
        _, cluster_utc = format_episode_meta(next_hour_ms)
        fr_threshold_e8 = int(
            (Decimal(str(args.fr_threshold_bps)) * BPS_TO_E8).to_integral_value(
                rounding=decimal.ROUND_HALF_UP
            )
        )
        output = {
            "next_hour_ms": next_hour_ms,
            "cluster_hour_utc": cluster_utc,
            "fr_threshold_e8": fr_threshold_e8,
            "max_treatments": args.max_treatments,
            "treatment_count": sum(1 for m in selected if not m["is_control"] and not m["is_anchor_btc"]),
            "has_treatment": _has_treatment(selected),
            "symbols": selected,
        }
        print(json.dumps(output, indent=2))
        return 0

    stop_flag = [False]

    def _on_signal(_signum: int, _frame: Any) -> None:
        stop_flag[0] = True

    for sig_name in ("SIGINT", "SIGTERM"):
        sig = getattr(signal, sig_name, None)
        if sig is not None:
            try:
                signal.signal(sig, _on_signal)
            except (ValueError, OSError):
                pass

    if args.smoke_seconds is not None:
        if args.smoke_seconds <= 0:
            print("error: --smoke-seconds must be positive", file=sys.stderr)
            return 1
        ok_disk, free_gib = has_sufficient_disk(args.out_dir, args.min_free_disk_gib)
        if not ok_disk:
            print(
                json.dumps(
                    {
                        "recorded": False,
                        "reason": "insufficient_disk_space",
                        "free_gib": round(free_gib, 3),
                        "min_free_disk_gib": args.min_free_disk_gib,
                    }
                )
            )
            return 0
        _, selected = run_discovery(
            args.fr_threshold_bps, args.mock_discovery_json, max_treatments=args.max_treatments
        )
        if not selected:
            print("error: no symbols discovered for smoke capture", file=sys.stderr)
            return 1
        now_ms = int(time.time() * 1000)
        end_ms = now_ms + args.smoke_seconds * 1000
        settle_ms = now_ms + (args.smoke_seconds * 1000) // 2
        dt = datetime.fromtimestamp(now_ms / 1000.0, tz=timezone.utc)
        episode_id = f"smoke_{dt.strftime('%Y%m%d_%H%M%SZ')}"
        cluster_utc = dt.strftime("%Y-%m-%dT%H:%M:%SZ")
        manifest = asyncio.run(
            _record_episode_async(
                out_dir=args.out_dir,
                t_settle_ms=settle_ms,
                window_start_ms=now_ms,
                window_end_ms=end_ms,
                episode_id=episode_id,
                cluster_hour_utc=cluster_utc,
                selected=selected,
                is_smoke=True,
                stop_flag=stop_flag,
                min_free_disk_gib=args.min_free_disk_gib,
                bbo_qty_throttle_ms=args.bbo_qty_throttle_ms,
            )
        )
        print(json.dumps(manifest, indent=2))
        return 0

    if args.daemon:
        target_hour_ms = next_utc_hour_ms()
        while not stop_flag[0]:
            now_ms = int(time.time() * 1000)
            if now_ms > target_hour_ms - WINDOW_PRE_MS + 30_000:
                target_hour_ms += HOUR_MS
                continue
            discover_at = target_hour_ms - DISCOVERY_LEAD_MS
            asyncio.run(_sleep_until_ms(discover_at, stop_flag))
            if stop_flag[0]:
                break
            ep_id, cluster_utc = format_episode_meta(target_hour_ms)
            ok_disk, free_gib = has_sufficient_disk(args.out_dir, args.min_free_disk_gib)
            if not ok_disk:
                print(
                    f"[warn] {ep_id}: insufficient disk free={free_gib:.3f} GiB < {args.min_free_disk_gib:.3f} GiB; skipping",
                    file=sys.stderr,
                )
                target_hour_ms += HOUR_MS
                continue
            try:
                _, selected = run_discovery(
                    args.fr_threshold_bps, args.mock_discovery_json, max_treatments=args.max_treatments
                )
            except Exception as exc:
                print(f"[warn] discovery error: {exc}", file=sys.stderr)
                target_hour_ms += HOUR_MS
                continue

            if not _has_treatment(selected):
                print(f"[info] {ep_id}: no treatment candidates >= {args.fr_threshold_bps} bps; skipping")
                target_hour_ms += HOUR_MS
                continue

            manifest = asyncio.run(
                _record_episode_async(
                    out_dir=args.out_dir,
                    t_settle_ms=target_hour_ms,
                    window_start_ms=target_hour_ms - WINDOW_PRE_MS,
                    window_end_ms=target_hour_ms + WINDOW_POST_MS,
                    episode_id=ep_id,
                    cluster_hour_utc=cluster_utc,
                    selected=selected,
                    is_smoke=False,
                    stop_flag=stop_flag,
                    min_free_disk_gib=args.min_free_disk_gib,
                    bbo_qty_throttle_ms=args.bbo_qty_throttle_ms,
                )
            )
            if manifest.get("recorded") is False:
                print(f"[warn] skipped {ep_id}: {manifest.get('reason')}", file=sys.stderr)
            else:
                print(f"[info] recorded {ep_id}: events={manifest['event_count']}")
            target_hour_ms += HOUR_MS
        return 0

    # Single-shot event-gated capture for upcoming UTC settlement hour.
    next_hour_ms = next_utc_hour_ms()
    discover_at = next_hour_ms - DISCOVERY_LEAD_MS
    if int(time.time() * 1000) < discover_at:
        asyncio.run(_sleep_until_ms(discover_at, stop_flag))
    if stop_flag[0]:
        return 0

    ep_id, cluster_utc = format_episode_meta(next_hour_ms)
    ok_disk, free_gib = has_sufficient_disk(args.out_dir, args.min_free_disk_gib)
    if not ok_disk:
        print(
            json.dumps(
                {
                    "episode_id": ep_id,
                    "recorded": False,
                    "reason": "insufficient_disk_space",
                    "free_gib": round(free_gib, 3),
                    "min_free_disk_gib": args.min_free_disk_gib,
                }
            )
        )
        return 0

    _, selected = run_discovery(
        args.fr_threshold_bps, args.mock_discovery_json, max_treatments=args.max_treatments
    )
    if not _has_treatment(selected):
        print(json.dumps({"episode_id": ep_id, "recorded": False, "reason": "no_treatment_candidates"}))
        return 0

    manifest = asyncio.run(
        _record_episode_async(
            out_dir=args.out_dir,
            t_settle_ms=next_hour_ms,
            window_start_ms=next_hour_ms - WINDOW_PRE_MS,
            window_end_ms=next_hour_ms + WINDOW_POST_MS,
            episode_id=ep_id,
            cluster_hour_utc=cluster_utc,
            selected=selected,
            is_smoke=False,
            stop_flag=stop_flag,
            min_free_disk_gib=args.min_free_disk_gib,
            bbo_qty_throttle_ms=args.bbo_qty_throttle_ms,
        )
    )
    print(json.dumps(manifest, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

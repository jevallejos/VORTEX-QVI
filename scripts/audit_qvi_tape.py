#!/usr/bin/env python3
"""O(1)-RAM tape auditor for VORTEX-QVI episode captures."""

import argparse
import gzip
import hashlib
import json
from pathlib import Path
import sys
from typing import Any

CRIT_PRE_MS = 30_000
CRIT_POST_MS = 180_000
DEFAULT_MAX_SKEW_MS = 2000
DEFAULT_MAX_TICKER_SKEW_MS = 10_000
HEX_LOWER = set("0123456789abcdef")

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

REQUIRED_MANIFEST_KEYS = (
    "schema_version",
    "episode_id",
    "cluster_hour_utc",
    "t_settle_ms",
    "window_start_ms",
    "window_end_ms",
    "tape_file",
    "sha256",
    "event_count",
    "max_clock_skew_ms",
    "symbols",
)

REQUIRED_SYMBOL_KEYS = (
    "symbol",
    "funding_interval_hours",
    "predicted_fr",
    "predicted_fr_e8",
    "settled_fr",
    "settled_fr_e8",
    "mark_price_settle_e8",
    "is_control",
    "is_anchor_btc",
    "l2_corrupted",
    "l2_gap_count",
    "has_binance_oracle",
)

TICKER_KEYS = (
    "mark_price_e8",
    "index_price_e8",
    "funding_rate_e8",
    "next_funding_time_ms",
    "open_interest_e8",
)


def _is_int(val: Any) -> bool:
    return isinstance(val, int) and not isinstance(val, bool)


def _is_num(val: Any) -> bool:
    return isinstance(val, (int, float)) and not isinstance(val, bool)


def _is_opt_int(val: Any) -> bool:
    return val is None or _is_int(val)


def _is_opt_num(val: Any) -> bool:
    return val is None or _is_num(val)


def _valid_levels(levels: Any) -> bool:
    if not isinstance(levels, list):
        return False
    for lvl in levels:
        if not isinstance(lvl, list) or len(lvl) != 2:
            return False
        if not _is_int(lvl[0]) or not _is_int(lvl[1]):
            return False
        if lvl[0] <= 0 or lvl[1] < 0:
            return False
    return True


def _validate_payload(kind: Any, payload: Any) -> str | None:
    if not isinstance(payload, dict):
        return "payload is not a JSON object"

    if kind in ("l2_snapshot", "l2_delta"):
        if not _is_int(payload.get("seq")) or payload["seq"] < 0:
            return f"{kind}: invalid seq"
        if not _is_int(payload.get("u")) or payload["u"] < 0:
            return f"{kind}: invalid u"
        if not _valid_levels(payload.get("bids")):
            return f"{kind}: invalid bids"
        if not _valid_levels(payload.get("asks")):
            return f"{kind}: invalid asks"
        return None

    if kind == "trade":
        if not _is_int(payload.get("price_e8")) or payload["price_e8"] <= 0:
            return "trade: invalid price_e8"
        if not _is_int(payload.get("qty_e8")) or payload["qty_e8"] < 0:
            return "trade: invalid qty_e8"
        if payload.get("side") not in ("buy", "sell"):
            return "trade: invalid side"
        if not isinstance(payload.get("trade_id"), str):
            return "trade: invalid trade_id"
        return None

    if kind == "ticker":
        for key in TICKER_KEYS:
            if key not in payload or not _is_opt_int(payload[key]):
                return f"ticker: invalid {key}"
        return None

    if kind == "liquidation":
        if not _is_int(payload.get("price_e8")) or payload["price_e8"] <= 0:
            return "liquidation: invalid price_e8"
        if not _is_int(payload.get("qty_e8")) or payload["qty_e8"] < 0:
            return "liquidation: invalid qty_e8"
        if payload.get("side") not in ("buy", "sell"):
            return "liquidation: invalid side"
        return None

    if kind == "binance_book_ticker":
        if not _is_int(payload.get("bid_price_e8")) or payload["bid_price_e8"] <= 0:
            return "binance_book_ticker: invalid bid_price_e8"
        if not _is_int(payload.get("bid_qty_e8")) or payload["bid_qty_e8"] < 0:
            return "binance_book_ticker: invalid bid_qty_e8"
        if not _is_int(payload.get("ask_price_e8")) or payload["ask_price_e8"] <= 0:
            return "binance_book_ticker: invalid ask_price_e8"
        if not _is_int(payload.get("ask_qty_e8")) or payload["ask_qty_e8"] < 0:
            return "binance_book_ticker: invalid ask_qty_e8"
        if not _is_int(payload.get("update_id")) or payload["update_id"] < 0:
            return "binance_book_ticker: invalid update_id"
        return None

    if kind == "binance_agg_trade":
        if not _is_int(payload.get("price_e8")) or payload["price_e8"] <= 0:
            return "binance_agg_trade: invalid price_e8"
        if not _is_int(payload.get("qty_e8")) or payload["qty_e8"] < 0:
            return "binance_agg_trade: invalid qty_e8"
        if payload.get("side") not in ("buy", "sell"):
            return "binance_agg_trade: invalid side"
        if not _is_int(payload.get("agg_id")) or payload["agg_id"] < 0:
            return "binance_agg_trade: invalid agg_id"
        return None

    return f"unknown kind: {kind!r}"


class BookAuditState:
    """Bounded per-symbol L2 state tracked during streaming audit."""

    def __init__(self) -> None:
        self.bids: dict[int, int] = {}
        self.asks: dict[int, int] = {}
        self.last_u: int | None = None
        self.last_seq: int | None = None
        self.crit_gaps = 0
        self.crit_seq_regressions = 0
        self.crit_crossed = 0

    def _is_crossed(self) -> bool:
        if not self.bids or not self.asks:
            return False
        return max(self.bids) >= min(self.asks)

    def apply_snapshot(
        self, seq: int, u: int, bids: list[list[int]], asks: list[list[int]], in_crit: bool
    ) -> None:
        self.bids = {p: q for p, q in bids if q > 0}
        self.asks = {p: q for p, q in asks if q > 0}
        self.last_u = u
        self.last_seq = seq
        if in_crit and self._is_crossed():
            self.crit_crossed += 1

    def apply_delta(
        self, seq: int, u: int, bids: list[list[int]], asks: list[list[int]], in_crit: bool
    ) -> None:
        if in_crit:
            if self.last_u is None or u != self.last_u + 1:
                self.crit_gaps += 1
            if self.last_seq is not None and seq < self.last_seq:
                self.crit_seq_regressions += 1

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
            self.crit_crossed += 1


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        while True:
            chunk = fh.read(1024 * 1024)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def _validate_manifest(manifest: Any, episode_dir: Path) -> tuple[list[str], Path | None]:
    errors: list[str] = []
    if not isinstance(manifest, dict):
        return ["manifest.json must be a JSON object"], None

    for key in REQUIRED_MANIFEST_KEYS:
        if key not in manifest:
            errors.append(f"missing manifest key: {key}")

    if manifest.get("schema_version") != 1 or not _is_int(manifest.get("schema_version")):
        errors.append(f"invalid schema_version: {manifest.get('schema_version')!r}")

    for str_key in ("episode_id", "cluster_hour_utc", "tape_file"):
        val = manifest.get(str_key)
        if not isinstance(val, str) or not val.strip():
            errors.append(f"invalid string field: {str_key}")

    for int_key in ("t_settle_ms", "window_start_ms", "window_end_ms", "event_count", "max_clock_skew_ms"):
        if not _is_int(manifest.get(int_key)):
            errors.append(f"invalid integer field: {int_key}")

    if not errors:
        if manifest["event_count"] < 0:
            errors.append("event_count must be >= 0")
        if manifest["max_clock_skew_ms"] < 0:
            errors.append("max_clock_skew_ms must be >= 0")
        if not (manifest["window_start_ms"] <= manifest["t_settle_ms"] <= manifest["window_end_ms"]):
            errors.append("window_start_ms <= t_settle_ms <= window_end_ms violated")

    sha = manifest.get("sha256")
    if not isinstance(sha, str) or len(sha) != 64 or not all(c in HEX_LOWER for c in sha):
        errors.append("sha256 must be 64 lowercase hex characters")

    symbols = manifest.get("symbols")
    if not isinstance(symbols, list) or not symbols:
        errors.append("symbols must be a non-empty list")
    else:
        for idx, item in enumerate(symbols):
            if not isinstance(item, dict):
                errors.append(f"symbols[{idx}] is not an object")
                continue
            for skey in REQUIRED_SYMBOL_KEYS:
                if skey not in item:
                    errors.append(f"symbols[{idx}] missing key {skey}")
            if not isinstance(item.get("symbol"), str) or not item["symbol"]:
                errors.append(f"symbols[{idx}]: invalid symbol")
            if not _is_int(item.get("funding_interval_hours")) or item["funding_interval_hours"] <= 0:
                errors.append(f"symbols[{idx}]: invalid funding_interval_hours")
            if not _is_num(item.get("predicted_fr")):
                errors.append(f"symbols[{idx}]: invalid predicted_fr")
            if not _is_int(item.get("predicted_fr_e8")):
                errors.append(f"symbols[{idx}]: invalid predicted_fr_e8")
            if not _is_opt_num(item.get("settled_fr")):
                errors.append(f"symbols[{idx}]: invalid settled_fr")
            if not _is_opt_int(item.get("settled_fr_e8")):
                errors.append(f"symbols[{idx}]: invalid settled_fr_e8")
            if (item.get("settled_fr") is None) != (item.get("settled_fr_e8") is None):
                errors.append(f"symbols[{idx}]: settled_fr and settled_fr_e8 nullability mismatch")
            if not _is_opt_int(item.get("mark_price_settle_e8")):
                errors.append(f"symbols[{idx}]: invalid mark_price_settle_e8")
            for bkey in ("is_control", "is_anchor_btc", "l2_corrupted", "has_binance_oracle"):
                if not isinstance(item.get(bkey), bool):
                    errors.append(f"symbols[{idx}]: {bkey} must be bool")
            if not _is_int(item.get("l2_gap_count")) or item["l2_gap_count"] < 0:
                errors.append(f"symbols[{idx}]: invalid l2_gap_count")

    tape_path: Path | None = None
    tape_rel = manifest.get("tape_file")
    if isinstance(tape_rel, str) and tape_rel:
        rel_path = Path(tape_rel)
        if rel_path.is_absolute() or ".." in rel_path.parts:
            errors.append(f"unsafe tape_file path: {tape_rel!r}")
        else:
            candidate = episode_dir / rel_path
            if not candidate.is_file():
                errors.append(f"tape_file does not exist: {candidate}")
            else:
                tape_path = candidate

    return errors, tape_path


def audit_episode(
    episode_dir: Path,
    max_skew_ms: int = DEFAULT_MAX_SKEW_MS,
    max_ticker_skew_ms: int = DEFAULT_MAX_TICKER_SKEW_MS,
) -> dict[str, Any]:
    """Audit one episode directory containing manifest.json."""
    manifest_path = episode_dir / "manifest.json"
    result: dict[str, Any] = {
        "episode_dir": str(episode_dir),
        "episode_id": episode_dir.name,
        "status": "FAIL",
        "sha256_ok": False,
        "manifest_event_count": 0,
        "observed_event_count": 0,
        "max_observed_skew_ms": 0,
        "max_observed_ticker_skew_ms": 0,
        "binance_agg_trade_count": 0,
        "warnings": [],
        "symbol_readiness": [],
        "errors": [],
    }
    errors: list[str] = result["errors"]

    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except Exception as exc:
        errors.append(f"failed to read manifest.json: {exc}")
        return result

    if isinstance(manifest, dict) and isinstance(manifest.get("episode_id"), str):
        result["episode_id"] = manifest["episode_id"]
    if isinstance(manifest, dict) and _is_int(manifest.get("event_count")):
        result["manifest_event_count"] = manifest["event_count"]

    m_errors, tape_path = _validate_manifest(manifest, episode_dir)
    errors.extend(m_errors)
    if errors or tape_path is None:
        return result

    actual_sha = _sha256_file(tape_path)
    if actual_sha != manifest["sha256"]:
        errors.append(f"sha256 mismatch: expected={manifest['sha256']} actual={actual_sha}")
        return result
    result["sha256_ok"] = True

    t_settle_ms: int = manifest["t_settle_ms"]
    crit_start_ms = t_settle_ms - CRIT_PRE_MS
    crit_end_ms = t_settle_ms + CRIT_POST_MS

    prev_recv_ns: int | None = None
    observed_count = 0
    max_observed_skew_ms = 0
    max_observed_ticker_skew_ms = 0
    binance_agg_trade_count = 0
    line_error_count = 0
    books: dict[str, BookAuditState] = {}

    def _add_line_err(msg: str) -> None:
        nonlocal line_error_count
        line_error_count += 1
        if len(errors) < 20:
            errors.append(msg)

    try:
        opener = (
            gzip.open(tape_path, "rt", encoding="utf-8")
            if tape_path.name.endswith(".gz")
            else open(tape_path, "rt", encoding="utf-8")
        )
        with opener as fh:
            for line_no, raw_line in enumerate(fh, 1):
                stripped = raw_line.rstrip("\r\n")
                if not stripped:
                    _add_line_err(f"line {line_no}: empty JSONL line")
                    continue
                try:
                    ev = json.loads(stripped)
                except json.JSONDecodeError as exc:
                    _add_line_err(f"line {line_no}: invalid JSON: {exc}")
                    continue

                observed_count += 1
                if not isinstance(ev, dict):
                    _add_line_err(f"line {line_no}: event is not an object")
                    continue
                if ev.get("v") != 1 or not _is_int(ev.get("v")):
                    _add_line_err(f"line {line_no}: invalid schema version v={ev.get('v')!r}")
                if ev.get("venue") not in ("bybit", "binance"):
                    _add_line_err(f"line {line_no}: invalid venue={ev.get('venue')!r}")
                sym = ev.get("symbol")
                if not isinstance(sym, str) or not sym.strip():
                    _add_line_err(f"line {line_no}: invalid symbol")
                    continue

                recv_ns = ev.get("recv_ns")
                exch_ms = ev.get("exch_ms")
                if not _is_int(recv_ns) or not _is_int(exch_ms):
                    _add_line_err(f"line {line_no}: invalid recv_ns or exch_ms")
                    continue

                if prev_recv_ns is not None and recv_ns < prev_recv_ns:
                    _add_line_err(
                        f"line {line_no}: non-monotonic recv_ns ({recv_ns} < {prev_recv_ns})"
                    )
                prev_recv_ns = recv_ns

                kind = ev.get("kind")
                payload = ev.get("payload")

                if exch_ms > 0:
                    skew_ms = abs((recv_ns // 1_000_000) - exch_ms)
                    if kind in REALTIME_MARKET_KINDS:
                        if skew_ms > max_observed_skew_ms:
                            max_observed_skew_ms = skew_ms
                        if skew_ms > max_skew_ms:
                            _add_line_err(
                                f"line {line_no}: clock skew {skew_ms}ms > {max_skew_ms}ms (kind={kind})"
                            )
                    elif kind == "ticker":
                        if skew_ms > max_observed_ticker_skew_ms:
                            max_observed_ticker_skew_ms = skew_ms
                        if skew_ms > max_ticker_skew_ms:
                            _add_line_err(
                                f"line {line_no}: ticker clock skew {skew_ms}ms > {max_ticker_skew_ms}ms"
                            )

                p_err = _validate_payload(kind, payload)
                if p_err is not None:
                    _add_line_err(f"line {line_no}: {p_err}")
                    continue

                if kind == "binance_agg_trade":
                    binance_agg_trade_count += 1

                if ev.get("venue") == "bybit" and kind in ("l2_snapshot", "l2_delta"):
                    ts_ms = exch_ms if exch_ms > 0 else (recv_ns // 1_000_000)
                    in_crit = crit_start_ms <= ts_ms <= crit_end_ms
                    book = books.setdefault(sym, BookAuditState())
                    if kind == "l2_snapshot":
                        book.apply_snapshot(
                            payload["seq"], payload["u"], payload["bids"], payload["asks"], in_crit
                        )
                    else:
                        book.apply_delta(
                            payload["seq"], payload["u"], payload["bids"], payload["asks"], in_crit
                        )
    except Exception as exc:
        errors.append(f"failed streaming tape {tape_path}: {exc}")
        return result

    result["observed_event_count"] = observed_count
    result["max_observed_skew_ms"] = max_observed_skew_ms
    result["max_observed_ticker_skew_ms"] = max_observed_ticker_skew_ms
    result["binance_agg_trade_count"] = binance_agg_trade_count

    if line_error_count > 20:
        errors.append(f"... {line_error_count - 20} additional line errors omitted")

    if observed_count != manifest["event_count"]:
        errors.append(
            f"event_count mismatch: manifest={manifest['event_count']} observed={observed_count}"
        )

    for sym_meta in manifest["symbols"]:
        sym = sym_meta["symbol"]
        book = books.get(sym)
        crit_gaps = book.crit_gaps if book else 0
        crit_seq_reg = book.crit_seq_regressions if book else 0
        crit_crossed = book.crit_crossed if book else 0
        has_l2_issue = (crit_gaps > 0) or (crit_seq_reg > 0) or (crit_crossed > 0)

        if has_l2_issue and not sym_meta["l2_corrupted"]:
            errors.append(
                f"{sym}: l2_corrupted is falsely false "
                f"(gaps={crit_gaps}, seq_reg={crit_seq_reg}, crossed={crit_crossed})"
            )

        settled_ready = sym_meta["settled_fr"] is not None and sym_meta["settled_fr_e8"] is not None
        result["symbol_readiness"].append(
            {
                "symbol": sym,
                "is_control": sym_meta["is_control"],
                "is_anchor_btc": sym_meta["is_anchor_btc"],
                "l2_corrupted": sym_meta["l2_corrupted"],
                "crit_gaps": crit_gaps,
                "crit_seq_regressions": crit_seq_reg,
                "crit_crossed": crit_crossed,
                "settled_fr_ready": settled_ready,
                "has_binance_oracle": sym_meta["has_binance_oracle"],
            }
        )

    oracle_symbols = [s["symbol"] for s in manifest["symbols"] if s.get("has_binance_oracle")]
    if oracle_symbols and binance_agg_trade_count == 0:
        result["warnings"].append(
            f"binance_agg_trade == 0 despite {len(oracle_symbols)} symbol(s) with "
            f"has_binance_oracle=True ({', '.join(oracle_symbols)})"
        )

    if not errors:
        result["status"] = "PASS"
    return result


def discover_episode_dirs(target: Path) -> list[Path]:
    if not target.exists():
        return []
    if (target / "manifest.json").is_file():
        return [target]
    if target.is_dir():
        return [p for p in sorted(target.iterdir()) if p.is_dir() and (p / "manifest.json").is_file()]
    return []


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="VORTEX-QVI O(1)-RAM Tape Auditor")
    parser.add_argument("path", type=Path, help="Episode directory or parent tapes directory")
    parser.add_argument(
        "--max-skew-ms",
        type=int,
        default=DEFAULT_MAX_SKEW_MS,
        help="Max allowed clock skew in ms for realtime market channels (default 2000)",
    )
    parser.add_argument(
        "--max-ticker-skew-ms",
        type=int,
        default=DEFAULT_MAX_TICKER_SKEW_MS,
        help="Max allowed clock skew in ms for throttled Bybit ticker metadata channel (default 10000)",
    )
    parser.add_argument("--json", action="store_true", help="Emit structured JSON report")
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_arg_parser().parse_args(argv)
    if args.max_skew_ms < 0:
        print("error: --max-skew-ms must be >= 0", file=sys.stderr)
        return 1
    if args.max_ticker_skew_ms < 0:
        print("error: --max-ticker-skew-ms must be >= 0", file=sys.stderr)
        return 1
    episode_dirs = discover_episode_dirs(args.path)
    if not episode_dirs:
        msg = f"no episode manifest.json found under: {args.path}"
        if args.json:
            print(json.dumps({"status": "FAIL", "episodes": [], "error": msg}, indent=2))
        else:
            print(f"FAIL: {msg}", file=sys.stderr)
        return 1

    reports = [
        audit_episode(
            ep_dir,
            max_skew_ms=args.max_skew_ms,
            max_ticker_skew_ms=args.max_ticker_skew_ms,
        )
        for ep_dir in episode_dirs
    ]
    overall_pass = all(r["status"] == "PASS" for r in reports)

    if args.json:
        print(
            json.dumps(
                {
                    "status": "PASS" if overall_pass else "FAIL",
                    "episode_count": len(reports),
                    "episodes": reports,
                },
                indent=2,
            )
        )
    else:
        for rep in reports:
            ready_cnt = sum(1 for s in rep["symbol_readiness"] if s["settled_fr_ready"])
            total_sym = len(rep["symbol_readiness"])
            print(
                f"[{rep['status']}] {rep['episode_id']} "
                f"events={rep['observed_event_count']}/{rep['manifest_event_count']} "
                f"skew_max={rep['max_observed_skew_ms']}ms "
                f"ticker_skew_max={rep['max_observed_ticker_skew_ms']}ms "
                f"binance_agg_trade={rep['binance_agg_trade_count']} "
                f"settled_fr={ready_cnt}/{total_sym}"
            )
            for sym_info in rep["symbol_readiness"]:
                print(
                    f"  - {sym_info['symbol']}: "
                    f"settled_ready={sym_info['settled_fr_ready']} "
                    f"l2_corrupted={sym_info['l2_corrupted']} "
                    f"crit_gaps={sym_info['crit_gaps']} "
                    f"oracle={sym_info['has_binance_oracle']}"
                )
            for warn in rep["warnings"]:
                print(f"  [warn] {warn}")
            for err in rep["errors"]:
                print(f"  ! {err}")

    return 0 if overall_pass else 1


if __name__ == "__main__":
    raise SystemExit(main())

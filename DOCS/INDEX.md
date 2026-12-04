# VORTEX-QVI Documentation & Entrypoint Index

## Forensic Closure & Governance Documents

- [AGENTS.md](../AGENTS.md) — Project Constitution: 5 Inviolable Constitutional Laws, Disjoint Module Ownership, and 6 Blocking Closure Gates (`24` lines).
- [PHASE_0_1_VORTEX_QVI_CLOSURE_REPORT.md](./PHASE_0_1_VORTEX_QVI_CLOSURE_REPORT.md) — Complete Phase 0 + Phase 1 Forensic Closure Report: compliance matrix, exact line-count inventory, LaTeX-to-`file:line` mathematical traceability, dimensional analysis, JSONL/`manifest.json` v1 schemas, fail-closed matrix, raw gate outputs, and `sniper-tokio` deployment runbook.

---

## Crate & Build Configuration

| File | Lines | Purpose |
| :--- | :---: | :--- |
| [Cargo.toml](../Cargo.toml) | 11 | Crate metadata (`vortex-qvi v0.1.0`, Rust `2021`, MSRV `1.75`) and exact 3 dependencies (`serde`, `serde_json`, `thiserror`) |
| [Cargo.lock](../Cargo.lock) | 128 | Locked dependency graph (`11` packages total) |
| [rustfmt.toml](../rustfmt.toml) | 3 | Formatter config (`edition = "2021"`, `max_width = 100`, `newline_style = "Unix"`) |
| [.gitattributes](../.gitattributes) | 11 | Enforces LF line endings on text files and binary mode on `.gz` |
| [.gitignore](../.gitignore) | 7 | Excludes `/target`, `__pycache__/`, `*.pyc`, `/tapes/`, `/tapes_smoke/`, `/data_local/`, `*.jsonl.gz` (`Cargo.lock` tracked) |

---

## Hexagonal Rust Source Architecture (`src/`, `21` files, max `341 <= 350` lines)

### Crate Entrypoints & Interfaces Layer (`src/interfaces/`)

- [src/lib.rs](../src/lib.rs) (`6` lines) — `#![forbid(unsafe_code)]`; exposes `application`, `domain`, `infrastructure`, and `interfaces`.
- [src/main.rs](../src/main.rs) (`5` lines) — `#![forbid(unsafe_code)]`; exits with `vortex_qvi::interfaces::cli::run_cli()`.
- [src/interfaces/mod.rs](../src/interfaces/mod.rs) (`2` lines) — Interfaces module export.
- [src/interfaces/cli.rs](../src/interfaces/cli.rs) (`41 <= 180` lines) — Subcommand router (`chassis-info`, `scan-qvi-funding`) and OS exit codes (`0` ok, `1` runtime/drift error, `2` CLI usage).
- [src/interfaces/cli_qvi.rs](../src/interfaces/cli_qvi.rs) (`240` lines) — CLI flags, text/JSON serialization, and fail-closed check for `global_max_abs_drift_e8 != 0`.

### Application Layer (`src/application/`)

- [src/application/mod.rs](../src/application/mod.rs) (`3` lines) — Application module exports.
- [src/application/sim_types.rs](../src/application/sim_types.rs) (`299` lines) — `ExecutionProfile` (`vip0_rtt50ms` binding + `vip0_rtt5ms`, `vip0_rtt250ms`, `diag_zero`), 9-variant directional `StrategyVariant` grid (`S1_*`, `S2_*`, `S3_*`), `SimConfig`, traces, and `build_scan_report`.
- [src/application/wire_exec.rs](../src/application/wire_exec.rs) (`154` lines) — FIFO `WireExecQueue` enforcing causal wire-flight release (`release_ns = submit_ns + rtt_ms * 1e6`) before `L2Book50::sweep_vwap`.
- [src/application/falsifier_qvi.rs](../src/application/falsifier_qvi.rs) (`329` lines) — $O(1)$-RAM causal episode simulator (`run_episode`, `scan_tapes_dir`), S1 Hawkes anti-knife gate, settlement, mandatory EOF flat close, and UTC-hour cluster aggregation.

### Infrastructure Layer (`src/infrastructure/`)

- [src/infrastructure/mod.rs](../src/infrastructure/mod.rs) (`1` line) — Infrastructure module export.
- [src/infrastructure/qvi_tape_reader.rs](../src/infrastructure/qvi_tape_reader.rs) (`307` lines) — Pure-Rust $O(1)$-RAM SHA-256 verifier, `manifest.json` v1 loader (`EpisodeManifest`, `SymbolManifest`), and streaming monotonic `TapeStreamReader` for `.jsonl` and `.jsonl.gz`.

### Domain Layer (`src/domain/`)

- [src/domain/mod.rs](../src/domain/mod.rs) (`9` lines) — Domain module exports.
- [src/domain/error.rs](../src/domain/error.rs) (`70` lines) — Fail-closed `QviError` hierarchy (`thiserror`).
- [src/domain/types.rs](../src/domain/types.rs) (`341` lines) — `SCALE_E8`, `BPS_TO_E8`, fixed-point newtypes (`PriceE8`, `QtyE8`, `NotionalE8`, `RateE8`), directional `mul_notional_ceil` / `mul_notional_floor`, and JSONL v1 `TapeEvent` / `TapePayload`.
- [src/domain/fees.rs](../src/domain/fees.rs) (`79` lines) — Bybit VIP-0 rates (`2.0` bps maker / `5.5` bps taker), `compute_fee_ceil_e8`, and `compute_funding_cashflow_e8` (`floor(-q * P_mark * fr)`).
- [src/domain/ledger.rs](../src/domain/ledger.rs) (`221` lines) — Checked `i128` `AccountLedger` with `apply_fill`, `apply_funding`, cost-basis flip accounting, and dual `verify_zero_drift`.
- [src/domain/orderbook_l2.rs](../src/domain/orderbook_l2.rs) (`260` lines) — `L2Book50` Top-50 `BTreeMap` order book enforcing `u == last_u + 1`, `seq >= last_seq`, `best_bid < best_ask`, and multi-level `sweep_vwap`.
- [src/domain/tim_hawkes.rs](../src/domain/tim_hawkes.rs) (`265` lines) — Coupled $O(1)$ bivariate double-exponential Hawkes (`rho_ema` causal `drho_dt`), square-root TIM (`I_trans`), and Binance orthogonal filter (`E_mech`).
- [src/domain/qvi_controller.rs](../src/domain/qvi_controller.rs) (`182` lines) — Closed-form quadratic finite-difference HJB-QVI boundary + Hawkes gate (`decide_with_hawkes_gate`, `decide`).
- [src/domain/normal_dist.rs](../src/domain/normal_dist.rs) (`111` lines) — High-precision `normal_cdf` (Cody TOMS 715) and `normal_inv_cdf` (Acklam + Halley refinement).
- [src/domain/stats.rs](../src/domain/stats.rs) (`285` lines) — Newey-West Bartlett HAC, dynamic Holm-Bonferroni (`M_cum = 311`, `t_crit_311 = 4.157646`), `DSR_311`, `n_min_311`, $H_0$ control, split-half stability, and binding-only `GateVerdict`.

---

## Phase 0 Scripts & Adversarial QA Suites

### Operational Scripts (`scripts/`)

- [scripts/record_qvi_funding_l2.py](../scripts/record_qvi_funding_l2.py) (`1357` lines) — Pure-stdlib event-gated Bybit + Binance collector with embedded RFC 6455 TLS WebSocket client, `--min-free-disk-gib`, `--max-treatments`, `L2ContinuityTracker`, funding-history REST reconciliation, and atomic `manifest.json` writer.
- [scripts/audit_qvi_tape.py](../scripts/audit_qvi_tape.py) (`539` lines) — $O(1)$-RAM streaming auditor validating `manifest.json`, SHA-256, monotonic `recv_ns`, clock skew (`<= 2000ms`), all 7 JSONL payloads, and critical-window L2 continuity.
- [scripts/run_qvi_sweep.ps1](../scripts/run_qvi_sweep.ps1) (`24` lines) — PowerShell runner invoking `audit_qvi_tape.py` followed by `cargo run --release -- scan-qvi-funding`.

### Adversarial QA Test Suites (`tests/`)

- [tests/qvi_math_and_ledger_tests.rs](../tests/qvi_math_and_ledger_tests.rs) (`986` lines, `6` tests) — Verifies 4-quadrant funding & zero-drift ledger lifecycle, 5-level L2 VWAP & crossed-book fail-closed, closed-form Hawkes+TIM superposition, HJB-QVI quadratic boundary & no-churn check, and UTC-hour clustering + Holm-311 / DSR-311 / binding gates.
- [tests/qvi_causality_e2e_tests.rs](../tests/qvi_causality_e2e_tests.rs) (`1569` lines, `6` tests) — Verifies bit-for-bit zero look-ahead prefix invariance and grid directions, `50ms` / `250ms` wire-flight latency execution, critical-window L2 gap fail-closed isolation, S1 Hawkes anti-knife gate, Python-to-Rust P0-3 parity CLI E2E, and Python recorder offline smoke + disk/treatment cap tests.

---

## Quick Command Entrypoints

| Task | Command |
| :--- | :--- |
| **Inspect immutable engine constants** | `vortex-qvi chassis-info [--json]` |
| **Run causal falsification sweep** | `vortex-qvi scan-qvi-funding --tapes <DIR> [--initial-cash-usd 100000] [--notional-usd 1000] [--fr-gate-bps 12.0] [--no-verify-sha256] [--json]` |
| **Dry-run Bybit symbol discovery** | `python3 scripts/record_qvi_funding_l2.py --dry-run-discovery --fr-threshold-bps 12.0` |
| **Run 30s live smoke capture** | `python3 scripts/record_qvi_funding_l2.py --out-dir ./tapes_smoke --smoke-seconds 30` |
| **Run production daemon capture** | `python3 scripts/record_qvi_funding_l2.py --out-dir /var/lib/vortex-qvi/tapes --daemon --fr-threshold-bps 12.0 --max-treatments 6 --min-free-disk-gib 3.0` |
| **Audit recorded episode tapes** | `python3 scripts/audit_qvi_tape.py <DIR> [--max-skew-ms 2000] [--json]` |
| **Run audit + release scan (PowerShell)** | `.\scripts\run_qvi_sweep.ps1 -TapesDir .\tapes` |
| **Run full test suite** | `$env:CARGO_BUILD_JOBS = "2"; cargo test --all-targets -- --nocapture` |

# VORTEX-QVI Phase 0 + Phase 1 Forensic Closure Report

**Project:** `VORTEX-QVI` (Causal HJB-QVI + Square-Root TIM + Bivariate Hawkes Funding Falsification Engine)  
**Crate Version:** `0.1.0` (Rust Edition `2021`, MSRV `1.75`)  
**Capital Risk Exposure:** **\$0.00 USD live capital at risk** (100% public market-data observation and offline causal replay; zero exchange API keys, zero private endpoints, zero live order-routing paths)  
**Status:** Phase 0 (L2/Cross-Venue Recorder & Auditor) + Phase 1 (Causal Hexagonal Rust Simulator & Statistical Falsifier) **SEALED — ALL 6 BLOCKING CLOSURE GATES PASSED**

---

## 1. Executive Summary & Constitutional Compliance Matrix

VORTEX-QVI implements a two-phase scientific falsification pipeline for cryptocurrency perpetual funding-settlement microstructure across Bybit Linear Perpetuals (primary execution venue) and Binance Futures (cross-venue price-discovery oracle):

1. **Phase 0 (`scripts/record_qvi_funding_l2.py`, `scripts/audit_qvi_tape.py`, `scripts/run_qvi_sweep.ps1`)**: Pure Python 3.10+ stdlib event-gated recorder and $O(1)$-RAM streaming auditor. Discovers upcoming top-of-hour UTC funding settlements (`|predicted_fr| >= 12.0 bps` treatments, `BTCUSDT` anchor, and top-2 `|predicted_fr| <= 1.0 bps` controls), records raw Bybit Top-50 L2 snapshots/deltas, trades, tickers, and forced liquidations alongside Binance `bookTicker` + `aggTrade` streams over an embedded RFC 6455 TLS WebSocket client into gzipped JSONL v1 (`events.jsonl.gz`), reconciles settled funding rates via Bybit REST `/v5/market/funding/history`, and seals an atomic `manifest.json` v1 with lowercase hex SHA-256.
2. **Phase 1 (`src/` + `tests/`)**: Clean hexagonal Rust engine (`vortex-qvi`) frozen to exactly 3 production crates (`serde`, `serde_json`, `thiserror`) and zero `[dev-dependencies]`. Streams `.jsonl` or `.jsonl.gz` tapes in $O(1)$ RAM, checks SHA-256 and monotonic `recv_ns` causality, enforces non-zero simulated wire flight (`t_exec >= t_submit + rtt_ms`), sweeps real Bybit Top-50 L2 depth with directional conservative rounding, evolves coupled $O(1)$ bivariate double-exponential Hawkes intensities + square-root Transient Impact Model (TIM) + Binance orthogonal filter, evaluates a closed-form HJB-QVI impulse/passive/cancel boundary, tracks all accounting in checked `i128` E8 integers (`|drift_e8| == 0`), and conducts multiple-testing falsification across $M_{\text{cum}} = 302 + 9 = 311$ cumulative hypotheses.

### Constitutional Compliance Matrix (5 Laws + 6 Blocking Closure Gates)

| Requirement | Constitutional Rule (`AGENTS.md`) | Implementation & Verification Evidence | Status |
| :--- | :--- | :--- | :--- |
| **Law 1: Dependencies** | `Cargo.toml` frozen to exact 3 deps (`serde`, `serde_json`, `thiserror`); zero `[dev-dependencies]`; pure stdlib Python | `Cargo.toml:8-11` lists only `serde = { version = "1", features = ["derive"] }`, `serde_json = "1"`, `thiserror = "2"`. Zero third-party Python imports in `scripts/*.py` (`scripts/record_qvi_funding_l2.py:4-25`, `scripts/audit_qvi_tape.py:4-10`). | **PASS** |
| **Law 2: Line Limits** | Every `src/**/*.rs <= 350` real lines after `cargo fmt`; `src/interfaces/cli.rs <= 180`; zero `#[rustfmt::skip]` | Max `src/**/*.rs` verified on disk is `341` lines (`src/domain/types.rs`); `src/interfaces/cli.rs` is `41` lines; `rustfmt.toml:1-3` active; 0 `rustfmt::skip` tokens. | **PASS** |
| **Law 3: Safety** | `#![forbid(unsafe_code)]` in `lib.rs` & `main.rs`; zero `.unwrap(`, `.expect(`, `panic!(`, `todo!(`, `unimplemented!(`, `unsafe` in `src/` | `#![forbid(unsafe_code)]` at `src/lib.rs:1` and `src/main.rs:1`. Gate 5 regex audit across all 21 files under `src/` returned `0` matches. | **PASS** |
| **Law 4: Encoding & Build** | 100% UTF-8 no-BOM + LF-only (`\n`) in every file; `$env:CARGO_BUILD_JOBS = "2"`; `Cargo.lock` tracked | `.gitattributes:1-11` enforces `eol=lf`; `.gitignore:1-7` ignores `/tapes_smoke/` and `/data_local/` while tracking `Cargo.lock`. Automated byte scan confirms `utf8=True`, `bom=False`, `crlf=False` across every file. | **PASS** |
| **Law 5: Accounting & Causality** | Checked `i128` E8 (`SCALE_E8 = 10^8`), `|drift_e8| == 0`, exact funding, EOF flat close, $O(1)$ RAM streaming, zero look-ahead (`t_exec >= t + rtt_ms` on L2 Top-50) | `AccountLedger::verify_zero_drift` (`src/domain/ledger.rs:164-187`), `compute_funding_cashflow_e8` (`src/domain/fees.rs:48-79`), EOF flat close (`src/application/falsifier_qvi.rs:69-85`), `TapeStreamReader` (`src/infrastructure/qvi_tape_reader.rs:187-279`), `WireExecQueue` (`src/application/wire_exec.rs:75-153`). E2E & CLI `GLOBAL_MAX_ABS_DRIFT_E8=0`. | **PASS** |
| **Gate 1: Formatting** | `cargo fmt --all -- --check` | Executed directly in verification run; `EXIT_GATE_1=0`. | **PASS** |
| **Gate 2: Linting** | `$env:CARGO_BUILD_JOBS = "2"; cargo clippy --all-targets --all-features -- -D warnings -W unreachable_pub` | Executed directly in verification run; 0 warnings, `EXIT_GATE_2=0`. | **PASS** |
| **Gate 3: Test Suite** | `$env:CARGO_BUILD_JOBS = "2"; cargo test --all-targets -- --nocapture` | 12/12 adversarial QA tests passed (`6/6` in `qvi_causality_e2e_tests.rs` + `6/6` in `qvi_math_and_ledger_tests.rs`), `EXIT_GATE_3=0`. | **PASS** |
| **Gate 4: Static Audits** | 3-dep `Cargo.toml` audit, `src/**/*.rs <= 350` (`cli.rs <= 180`), `python -m py_compile` on `scripts/*.py` | `MAX_SRC_RS_LINES=341`, `cli.rs=41`, `EXIT_PY_COMPILE=0`. | **PASS** |
| **Gate 5: Forbidden Tokens** | Zero forbidden panic/unsafe/skip patterns in `src/` | `FORBIDDEN_MATCHES=0` across all files in `src/`. | **PASS** |
| **Gate 6: Encoding, CLI E2E & DOCS Seal** | UTF-8 no-BOM + LF-only; `audit_qvi_tape.py`, `vortex-qvi chassis-info`, `vortex-qvi scan-qvi-funding` (`GLOBAL_MAX_ABS_DRIFT_E8=0`); `DOCS/` sealed | All files UTF-8 no-BOM LF-only; post-patch E2E passed on episode `20261203_1600Z` (`EXIT_AUDIT_TAPE=0`, `EXIT_SCAN=0`, `GLOBAL_MAX_ABS_DRIFT_E8=0`, `diag_zero - vip0_rtt50ms = +11.000 bps`); `DOCS/` sealed. | **PASS** |

---

## 2. Complete File Inventory (Exact Line Counts & Hexagonal Layers)

Every line count below was directly measured on disk (UTF-8, LF-delimited lines):

### Hexagonal Dependency Architecture

```mermaid
flowchart LR
    CLI["Interfaces Layer (src/interfaces/ + lib.rs, main.rs)"] --> APP["Application Layer (src/application/)"]
    APP --> DOM["Domain Layer (src/domain/)"]
    APP --> INFRA["Infrastructure Layer (src/infrastructure/)"]
    INFRA --> DOM
    SCRIPTS["Phase 0 Scripts (scripts/*.py, *.ps1)"] -. "JSONL v1 + manifest.json v1" .-> INFRA
```

### Repository Inventory Table

| Layer / Category | File Path | Exact Lines | Limit / Rule | Primary Responsibility |
| :--- | :--- | :---: | :---: | :--- |
| **Root / Config** | `.gitattributes` | 11 | LF + binary `.gz` | Enforces `eol=lf` across `.rs`, `.toml`, `.py`, `.ps1`, `.md`, `.json`, `.jsonl` |
| **Root / Config** | `.gitignore` | 7 | — | Excludes `/target`, `__pycache__/`, `*.pyc`, `/tapes/`, `/tapes_smoke/`, `/data_local/`, `*.jsonl.gz` (`Cargo.lock` tracked) |
| **Root / Config** | `AGENTS.md` | 24 | Constitution | Defines 5 Constitutional Laws, disjoint ownership, and 6 Blocking Closure Gates |
| **Root / Config** | `Cargo.toml` | 11 | Exact 3 deps | Crate manifest: `serde`, `serde_json`, `thiserror`; zero `[dev-dependencies]` |
| **Root / Config** | `Cargo.lock` | 128 | Lockfile | Deterministic dependency lock for the 3 crates and proc-macro transitive tree |
| **Root / Config** | `rustfmt.toml` | 3 | Formatter | `edition = "2021"`, `max_width = 100`, `newline_style = "Unix"` |
| **Domain** | `src/domain/mod.rs` | 9 | `<= 350` | Exports the 9 domain submodules |
| **Domain** | `src/domain/error.rs` | 70 | `<= 350` | Unified `QviError` fail-closed error enum (`thiserror`) |
| **Domain** | `src/domain/types.rs` | **341** | `<= 350` | `SCALE_E8`, `BPS_TO_E8`, `PriceE8`, `QtyE8`, `NotionalE8`, `RateE8`, directional ceil/floor math, JSONL v1 `TapeEvent` / `TapePayload` |
| **Domain** | `src/domain/fees.rs` | 79 | `<= 350` | VIP-0 maker/taker fees (`2.0`/`5.5` bps), `compute_fee_ceil_e8`, `compute_funding_cashflow_e8` |
| **Domain** | `src/domain/ledger.rs` | 221 | `<= 350` | Checked `i128` `AccountLedger` with `apply_fill`, `apply_funding`, cost-basis flips, dual `verify_zero_drift` |
| **Domain** | `src/domain/orderbook_l2.rs` | 260 | `<= 350` | `L2Book50` Top-50 `BTreeMap` book, `u == last_u + 1` continuity, uncrossed invariant, `sweep_vwap` |
| **Domain** | `src/domain/tim_hawkes.rs` | 265 | `<= 350` | Coupled $O(1)$ bivariate double-exponential Hawkes (`rho_ema` causal `drho_dt`), square-root TIM, Binance lead filter |
| **Domain** | `src/domain/qvi_controller.rs` | 182 | `<= 350` | Closed-form quadratic HJB-QVI boundary + Hawkes deceleration gate (`decide_with_hawkes_gate`, `decide`) |
| **Domain** | `src/domain/normal_dist.rs` | 111 | `<= 350` | Cody TOMS 715 `normal_cdf` + Acklam/Halley `normal_inv_cdf` ($< 10^{-14}$ tail accuracy) |
| **Domain** | `src/domain/stats.rs` | 285 | `<= 350` | Newey-West Bartlett HAC, dynamic Holm-Bonferroni (`M_cum = 311`), `DSR_311`, `n_min_311`, `H0`/split-half gates |
| **Infrastructure** | `src/infrastructure/mod.rs` | 1 | `<= 350` | Exports `qvi_tape_reader` |
| **Infrastructure** | `src/infrastructure/qvi_tape_reader.rs` | 307 | `<= 350` | Pure-Rust $O(1)$-RAM streaming SHA-256, `manifest.json` validator, `TapeStreamReader` (`.jsonl`/`.jsonl.gz`) |
| **Application** | `src/application/mod.rs` | 3 | `<= 350` | Exports `falsifier_qvi`, `sim_types`, `wire_exec` |
| **Application** | `src/application/sim_types.rs` | 299 | `<= 350` | 4 execution profiles, 9 directional strategy variants, `SimConfig`, traces, `build_scan_report` |
| **Application** | `src/application/wire_exec.rs` | 154 | `<= 350` | FIFO `WireExecQueue` enforcing `release_ns = submit_ns + rtt_ms * 1e6` before L2 sweep |
| **Application** | `src/application/falsifier_qvi.rs` | 329 | `<= 350` | Causal $O(1)$-RAM episode runner (`36` slots = `4 profiles x 9 variants`), Hawkes S1 gate, settlement, EOF flat close |
| **Interfaces + Root** | `src/lib.rs` | 6 | `<= 350` | `#![forbid(unsafe_code)]`; exposes clean hexagonal layers |
| **Interfaces + Root** | `src/main.rs` | 5 | `<= 350` | `#![forbid(unsafe_code)]`; exits with `cli::run_cli()` |
| **Interfaces** | `src/interfaces/mod.rs` | 2 | `<= 350` | Exports `cli`, `cli_qvi` |
| **Interfaces** | `src/interfaces/cli.rs` | **41** | **`<= 180`** | Top-level CLI dispatcher (`chassis-info`, `scan-qvi-funding`) and error exit-code mapping |
| **Interfaces** | `src/interfaces/cli_qvi.rs` | 240 | `<= 350` | `chassis-info` and `scan-qvi-funding` argument parsing, text/JSON output, drift fail-closed exit |
| **Scripts** | `scripts/record_qvi_funding_l2.py` | 1357 | Python stdlib | Event-gated Bybit+Binance WebSocket collector, `--min-free-disk-gib`, `--max-treatments`, `L2ContinuityTracker`, atomic manifest |
| **Scripts** | `scripts/audit_qvi_tape.py` | 539 | Python stdlib | $O(1)$-RAM tape auditor verifying manifest, SHA-256, monotonicity, skew, all 7 JSONL payloads, L2 gaps |
| **Scripts** | `scripts/run_qvi_sweep.ps1` | 24 | PowerShell | Runs `audit_qvi_tape.py` then `cargo run --release -- scan-qvi-funding` with `CARGO_BUILD_JOBS=2` |
| **QA Tests** | `tests/qvi_math_and_ledger_tests.rs` | 986 | Adversarial QA | 6 tests: 4-quadrant funding/ledger, 5-level L2 VWAP/crossed, Hawkes/TIM analytic, QVI quadratic boundary + no-churn, stats/UTC clusters |
| **QA Tests** | `tests/qvi_causality_e2e_tests.rs` | 1569 | Adversarial QA | 6 tests: zero look-ahead bit-identicality + grid directions, 50ms/250ms wire latency, critical L2 gap fail-closed, S1 Hawkes gate, P0-3 parity CLI E2E, Python offline smoke |
| **Forensic Docs** | `DOCS/PHASE_0_1_VORTEX_QVI_CLOSURE_REPORT.md` | (this file) | Sealed | Complete Phase 0 + Phase 1 forensic closure report |
| **Forensic Docs** | `DOCS/INDEX.md` | — | Sealed | Master documentation and repository entrypoint index |

**Line-Limit Verification Summary:**
- Maximum real line count across all 21 files under `src/**/*.rs`: **`341 <= 350`** (`src/domain/types.rs`).
- `src/interfaces/cli.rs`: **`41 <= 180`**.
- Total Rust source (`src/**/*.rs`): `3,210` lines (`1,823` domain + `308` infrastructure + `785` application + `294` interfaces/root).
- Total Python/PS1 (`scripts/*`): `1,920` lines; total QA tests (`tests/*.rs`): `2,555` lines.

---

## 3. Mathematical Traceability ($\LaTeX \to \texttt{file:line}$) & Dimensional Analysis

### 3.1 E8 Fixed-Point Accounting, VIP-0 Fees, Funding Settlement & Drift Conservation

All monetary quantities, prices, base quantities, and dimensionless rates are represented in checked signed 128-bit integers (`i128`) scaled by $\text{SCALE}_{E8} = 10^8$ (`src/domain/types.rs:6`) and $\text{BPS\_TO\_E8} = 10^4$ (`src/domain/types.rs:9`), with $\text{DENOM}_{E16} = \text{SCALE}_{E8}^2 = 10^{16}$ (`src/domain/fees.rs:11`).

- **Directional Fill Notional** (`mul_notional_raw`, `mul_notional_ceil`, `mul_notional_floor` at `src/domain/types.rs:162-193`, called in `AccountLedger::apply_fill` at `src/domain/ledger.rs:77-80`):
  $$N_{\text{buy}, E8} = \left\lceil \frac{P_{E8} \cdot Q_{E8}}{10^8} \right\rceil = \left\lfloor \frac{P_{E8} Q_{E8} + 10^8 - 1}{10^8} \right\rfloor, \qquad N_{\text{sell}, E8} = \left\lfloor \frac{P_{E8} \cdot Q_{E8}}{10^8} \right\rfloor$$
  Buy outflows round up; sell inflows round down (conservative against the trader).

- **VIP-0 Conservative Ceil Fees** (`VIP0_MAKER_FEE_E8 = 20_000`, `VIP0_TAKER_FEE_E8 = 55_000`, `ZERO_FEE_E8 = 0` at `src/domain/fees.rs:5-9`; `compute_fee_ceil_e8` at `src/domain/fees.rs:18-37`):
  $$F_{E8} = \left\lceil \frac{N_{E8} \cdot r_{E8}}{10^8} \right\rceil$$
  When $N_{E8} \cdot r_{E8}$ overflows `i128::MAX`, `src/domain/fees.rs:34-36` splits $N_{E8}$ into $(N_{E8} / 10^8)$ and $(N_{E8} \bmod 10^8)$ before ceiling.

- **Exact Funding Cashflow** (`compute_funding_cashflow_e8` at `src/domain/fees.rs:48-79`, `funding_from_hi_lo` at `src/domain/fees.rs:39-43`, invoked in `AccountLedger::apply_funding` at `src/domain/ledger.rs:150-161`):
  $$CF_{\text{fund}, E8} = \left\lfloor \frac{-q_{E8} \cdot P_{\text{mark}, E8}(T_{\text{settle}}) \cdot \text{fr}_{E8}}{10^{16}} \right\rfloor$$
  Implemented via `div_euclid(DENOM_E16)` so negative payments round away from zero (paying 1 extra satoshi) and positive receipts round toward zero (floor toward $-\infty$), with 128-bit Euclidean `hi`/`lo` decomposition (`src/domain/fees.rs:65-78`) preventing intermediate overflow.

- **Cost-Basis & Realized PnL State Transitions** (`AccountLedger::update_basis` at `src/domain/ledger.rs:116-147`, with fill sign $s = +1$ for Buy, $s = -1$ for Sell):
  1. *Same-direction open or increase* (`pos_e8 == 0` or $\operatorname{sgn}(q) = s$, lines 124–128):
     $$q' = q + s Q, \qquad C_{\text{open}}' = C_{\text{open}} + s N, \qquad \Delta \text{PnL}_{\text{real}} = 0$$
  2. *Partial or exact reduction* ($Q \le |q|$, lines 130–139):
     $$C_{\text{closed}} = \begin{cases} C_{\text{open}}, & Q = |q| \\ \text{trunc}\!\left(\dfrac{C_{\text{open}} \cdot Q}{|q|}\right), & Q < |q| \end{cases}, \qquad C_{\text{open}}' = C_{\text{open}} - C_{\text{closed}}, \qquad \Delta \text{PnL}_{\text{real}} = -C_{\text{closed}} - s N$$
  3. *Sign flip across zero* ($Q > |q|$, lines 140–147):
     $$N_{\text{close}} = \left\lfloor \frac{N \cdot |q|}{Q} \right\rfloor, \qquad \Delta \text{PnL}_{\text{real}} = -C_{\text{open}} - s N_{\text{close}}, \qquad C_{\text{open}}' = s \cdot (N - N_{\text{close}})$$

- **Dual Conservation Invariants (`|drift_e8| == 0`)** (`AccountLedger::verify_zero_drift` at `src/domain/ledger.rs:164-187`, executed at the tail of every `apply_fill` and `apply_funding`):
  $$d_{\text{cf}, E8} = C_{E8} - \left(C_{0, E8} + N_{\text{sell,cum}, E8} - N_{\text{buy,cum}, E8} - F_{\text{cum}, E8} + CF_{\text{fund,cum}, E8}\right) = 0$$
  $$d_{\text{pnl}, E8} = \left(C_{E8} + C_{\text{open}, E8}\right) - \left(C_{0, E8} + \text{PnL}_{\text{real}, E8} - F_{\text{cum}, E8} + CF_{\text{fund,cum}, E8}\right) = 0$$
  Non-zero drift immediately aborts with `QviError::AccountingDrift`. At EOF (`src/application/falsifier_qvi.rs:69-85`), all residual open positions execute `OrderReason::EofFlat` against the terminal valid book so $q_{E8} = 0$, $C_{\text{open}, E8} = 0$, and $\text{NetPnL}_{E8} = C_{E8} - C_{0, E8}$ (`src/domain/ledger.rs:210-220`).

---

### 3.2 L2 Top-50 Multi-Level VWAP Sweep & Book Integrity

Tracked per symbol in `L2Book50` (`src/domain/orderbook_l2.rs:24-260`) using sorted `BTreeMap<i128, i128>` price-to-quantity maps capped at `TOP_LEVELS = 50` per side (`src/domain/orderbook_l2.rs:10, 115-120`):

- **Continuity & Uncrossed Invariants**:
  - `apply_delta` (`src/domain/orderbook_l2.rs:69-99`) rejects uninitialized/corrupted books and enforces $u = u_{\text{last}} + 1$ (`L2SequenceGap`, lines 83–90) and $\text{seq} \ge \text{seq}_{\text{last}}$ (`CorruptedBook`, lines 91–97).
  - `commit` (`src/domain/orderbook_l2.rs:101-137`) enforces strict separation $\text{best\_bid}_{E8} < \text{best\_ask}_{E8}$; any $\text{best\_bid}_{E8} \ge \text{best\_ask}_{E8}$ sets `self.corrupted = true` and emits `QviError::CrossedOrderBook` (lines 124–135).
- **Multi-Level VWAP & Slippage** (`sweep_vwap` at `src/domain/orderbook_l2.rs:140-172`, `sweep_iter` at lines 235–260, `half_spread_bps` at lines 193–197, `l2_impact_bps` at lines 200–210):
  - Buy orders sweep ascending asks; sell orders sweep descending bids with per-level take $q_i = \min(Q_{\text{rem}}, Q_i)$ and directional notional $N_i$.
  $$\text{VWAP}_{\text{buy}, E8} = \left\lceil \frac{\left(\sum_i N_{i, E8}\right) \cdot 10^8}{\sum_i q_{i, E8}} \right\rceil, \qquad \text{VWAP}_{\text{sell}, E8} = \left\lfloor \frac{\left(\sum_i N_{i, E8}\right) \cdot 10^8}{\sum_i q_{i, E8}} \right\rfloor$$
  $$P_{\text{mid}} = \frac{P_{\text{bid}} + P_{\text{ask}}}{2}, \qquad s_{\text{half}} = \frac{P_{\text{ask}} - P_{\text{bid}}}{2 P_{\text{mid}}} \cdot 10^4\ \text{bps}$$
  $$\text{impact}_{\text{buy}} = \max\!\left(0, \frac{\text{VWAP}_{\text{buy}} - P_{\text{ask}}}{P_{\text{mid}}} \cdot 10^4\right), \qquad \text{impact}_{\text{sell}} = \max\!\left(0, \frac{P_{\text{bid}} - \text{VWAP}_{\text{sell}}}{P_{\text{mid}}} \cdot 10^4\right)$$
  In `WireExecQueue::drain_ready` (`src/application/wire_exec.rs:128-136`), `sweep.depth_exhausted == true` fails closed with `QviError::EmptyOrderBook`.

---

### 3.3 Coupled $O(1)$ Bivariate Double-Exponential Hawkes + Square-Root TIM + Binance Lead Filter

Implemented in `TimHawkesParams` (`src/domain/tim_hawkes.rs:8-96`) and `HawkesTimState` (`src/domain/tim_hawkes.rs:103-265`):

- **Default Calibration (`src/domain/tim_hawkes.rs:27-48`)**:
  - Hawkes baselines/kernels: $\mu_+ = \mu_- = 0.5\text{ s}^{-1}$, $\alpha_{\text{self}, f} = 0.25\text{ s}^{-1}$, $\alpha_{\text{self}, s} = 0.02\text{ s}^{-1}$, $\alpha_{\text{cross}, f} = 0.05\text{ s}^{-1}$, $\alpha_{\text{cross}, s} = 0.01\text{ s}^{-1}$, $\beta_f = 1.0\text{ s}^{-1}$, $\beta_s = 0.05\text{ s}^{-1}$.
  - Bybit TIM: $c_f = 1.8\text{ bps}$, $c_s = 0.9\text{ bps}$, $\kappa_f = 0.4\text{ s}^{-1}$, $\kappa_s = 0.02\text{ s}^{-1}$, $V_{\text{ref}} = 10{,}000\text{ USD}$.
  - Binance oracle filter: $c_{\text{lead}} = 1.2\text{ bps}$, $\kappa_{\text{lead}} = 0.01\text{ s}^{-1}$, $\beta_{\text{lead}} = 0.5$.
- **$O(1)$ Causal Decay (`advance_time` at `src/domain/tim_hawkes.rs:137-167`)** for $\Delta t = (t_n - t_{n-1}) / 10^9 \ge 0$:
  $$R_{\pm, k}(t_n^-) = R_{\pm, k}(t_{n-1}) e^{-\beta_k \Delta t}, \quad I_k(t_n^-) = I_k(t_{n-1}) e^{-\kappa_k \Delta t}\ (k \in \{f, s\}), \quad I_{\text{perm,lead}}(t_n^-) = I_{\text{perm,lead}}(t_{n-1}) e^{-\kappa_{\text{lead}} \Delta t}$$
- **Event Impulses (`on_bybit_trade` lines 170–190, `on_binance_trade` lines 193–205, `on_liquidation` lines 208–215)**:
  - Bybit trade ($s_n \in \{\text{Buy}, \text{Sell}\}$, $\varepsilon_n = +1$ Buy / $-1$ Sell, notional $V_n > 0$):
    $$R_{+, k}(t_n^+) = R_{+, k}(t_n^-) + \mathbb{I}_{s_n=\text{Buy}}, \quad R_{-, k}(t_n^+) = R_{-, k}(t_n^-) + \mathbb{I}_{s_n=\text{Sell}}$$
    $$I_k(t_n^+) = I_k(t_n^-) + \varepsilon_n \sqrt{\frac{V_n}{V_{\text{ref}}}} c_k \quad (k \in \{f, s\})$$
  - Bybit forced liquidation: maps `side` via `side.opposite()` (`src/domain/tim_hawkes.rs:214`) because Bybit reports the liquidated holder's side (`Buy` = forced market sell; `Sell` = forced market buy).
  - Binance aggressive trade:
    $$I_{\text{perm,lead}}(t_n^+) = I_{\text{perm,lead}}(t_n^-) + \varepsilon_n^{\text{bin}} \sqrt{\frac{V_n^{\text{bin}}}{V_{\text{ref}}}} c_{\text{lead}}$$
- **Derived Intensities, Causal EMA Slope & Orthogonal Mechanical Dislocation (`recompute_derived` lines 231–251, `update_rho_ema` lines 217–229, `RHO_EMA_TAU_SEC = 0.5` line 99)**:
  $$R_+ = \alpha_{\text{self}, f} R_{+, f} + \alpha_{\text{self}, s} R_{+, s} + \alpha_{\text{cross}, f} R_{-, f} + \alpha_{\text{cross}, s} R_{-, s}$$
  $$R_- = \alpha_{\text{self}, f} R_{-, f} + \alpha_{\text{self}, s} R_{-, s} + \alpha_{\text{cross}, f} R_{+, f} + \alpha_{\text{cross}, s} R_{+, s}$$
  $$\lambda_+ = \mu_+ + R_+, \qquad \lambda_- = \mu_- + R_-, \qquad \rho_t = \frac{(\lambda_+ - \mu_+) + (\lambda_- - \mu_-)}{\lambda_+ + \lambda_-}$$
  With exact continuous-time exponential filtering over linear interpolation on $[t_{n-1}, t_n]$ ($x = \Delta t / \tau_\rho$, $\phi = (1 - e^{-x})/x$, $\tau_\rho = 0.5\text{ s}$):
  $$\rho_{\text{ema}}(t_n) = e^{-x}\rho_{\text{ema}}(t_{n-1}) + (1 - \phi)\rho(t_n^-) + (\phi - e^{-x})\rho(t_{n-1}), \qquad \frac{d\rho}{dt} = \frac{\rho_t - \rho_{\text{ema}}}{\tau_\rho}$$
  *(Updated before and after trade jumps without shifting $\rho_{\text{ema}}$ instantaneously on Dirac arrivals, ensuring $d\rho/dt > 0$ persists across asynchronous post-trade L2 updates until Hawkes cools below $\rho_{\text{ema}}$.)*
  $$I_{\text{trans}} = I_{\text{fast}} + I_{\text{slow}}, \qquad E_{\text{mech}} = I_{\text{trans}} - \beta_{\text{lead}} I_{\text{perm,lead}}$$
- **9-Variant Directional Hypothesis Mapping (`StrategyVariant::eval_ctx` at `src/application/sim_types.rs:80-129`, enforced in `Ctx::eval` at `src/application/falsifier_qvi.rs:221-280`)**:
  - **S1** (`S1_30s`, `S1_90s`, `S1_180s` on $[T_{\text{settle}}, T_{\text{settle}} + w]$): $\mathbb{E}[\alpha] = -E_{\text{mech}}$, $\text{dir} = -\operatorname{sgn}(\text{fr}_{\text{settled}})$ (strictly causal post-settlement only, 0 funding, `require_decel_on_open = true`).
  - **S2** (`S2_5s`, `S2_15s`, `S2_60s` on $[T_{\text{settle}}, T_{\text{settle}} + w]$): $\mathbb{E}[\alpha] = +I_{\text{trans}}$, $\text{dir} = +\operatorname{sgn}(\text{fr}_{\text{settled}})$ (strictly causal post-settlement only, 0 funding).
  - **S3** (`S3_10s`, `S3_60s`, `S3_180s` on $[T_{\text{settle}} - w, T_{\text{settle}}]$): $\mathbb{E}[\alpha] = -\text{fr}_{\text{pred,bps}}$, $\text{dir} = -\operatorname{sgn}(\text{fr}_{\text{pred}})$ (pre-settle funding harvest crossing $T_{\text{settle}}$).
- **Online Mid-Price EWMA Volatility (`src/application/falsifier_qvi.rs:176-182`)**: initialized at $\sigma_{\text{bps}} = 10.0$, updated per L2 change via $a = 1 - e^{-\Delta t / 10}$, $\sigma_{\text{inst}} = \min(|\ln(P_{\text{mid}} / P_{\text{mid,prev}}) \cdot 10^4| / \sqrt{\max(\Delta t, 10^{-3})}, 200)$, clamped to $[1.0, 200.0]\text{ bps}/\sqrt{\text{s}}$.

---

### 3.4 Closed-Form Quadratic HJB-QVI Impulse Controller & Anti-Knife-Catching Gate

Implemented in `QviControllerParams` (`src/domain/qvi_controller.rs:7-25`: $\gamma_{\text{risk}} = 0.0005$, $k_{\text{as}} = 1.5$, $k_{\text{as,drift}} = 0.5$, $\rho_{\text{crit}} = 0.85$, $\delta_{\text{min,passive}} = 0.25$), `decide_with_hawkes_gate` (`src/domain/qvi_controller.rs:115-177`), and `decide` (`:180-182`):

1. **Fail-Closed Input Guard (`inputs_valid`, lines 68–93, 120–137)**: Any non-finite value or negative non-signed field returns `QviDecision::Cancel { reason: CancelReason::InvalidMarketInput }`.
2. **Exact Quadratic Finite-Difference Advantage & Impulse Hurdle (lines 125–145)**:
   Evaluates discrete position-change cost of $\frac{1}{2}\gamma_{\text{risk}} \sigma_{\text{bps}}^2 \tau_{\text{rem}} q^2$ for unit candidate steps $e \in \{+1\ (\text{Long}), -1\ (\text{Short})\}$:
   $$g_{\text{eff}}(e) = e\,\mathbb{E}[\alpha] - \gamma_{\text{risk}} \sigma_{\text{bps}}^2 \tau_{\text{rem}} \left(e\,r_{\text{inv}} + 0.5\right), \qquad c_{\text{impulse}} = s_{\text{half}} + c_{\text{tkr}} + \text{impact}_{L2}$$
   where $r_{\text{inv}} = \frac{q \cdot P_{\text{mid}}}{N_{\text{order}}}$ (`src/application/falsifier_qvi.rs:250`). A flat state ($r_{\text{inv}} = 0$) pays $+0.5 K$ on open so high-$\sigma$ opens cannot immediately trigger self-liquidation on the next tick.
3. **Direction Ranking & Hawkes Anti-Knife-Catching Gate (`is_reducing` lines 95–97, `hawkes_allows` lines 99–112, loop lines 139–154)**:
   Candidate directions are ordered by $\text{net\_adv}(e) = g_{\text{eff}}(e) - c_{\text{impulse}} > 0$:
   - Inventory-reducing moves (`is_reducing`: $|r_{\text{inv}}| > 10^{-12} \land e \cdot r_{\text{inv}} < 0$) **always bypass** $\rho_{\text{crit}}$ and $d\rho/dt$.
   - Opening/increasing moves are blocked if $\rho_t \ge \rho_{\text{crit}} = 0.85$; for **S1** (`require_decel_on_open = true`, wired at `falsifier_qvi.rs:263-264`), fresh entries additionally require $d\rho/dt < 0$.
4. **Critical Hawkes Withdrawal (lines 156–160)**: If no impulse fired and $\rho_t \ge \rho_{\text{crit}}$, emits `Cancel { reason: CriticalHawkesRegime }`.
5. **Adverse-Selection Withdrawal (lines 162–170)**:
   $$c_{\text{as}} = k_{\text{as}} \rho_t + k_{\text{as,drift}} \max\!\left(\frac{d\rho}{dt}, 0\right) + 0.5 |\mathbb{E}[\alpha]|$$
   If $c_{\text{as}} \ge (s_{\text{half}} - c_{\text{mkr}}) - \delta_{\text{min,passive}}$, emits `Cancel { reason: AdverseSelectionDominates }`.
6. **Passive Continuation Region (lines 172–176)**: Uses continuous gradient $g_{\text{cont}} = \mathbb{E}[\alpha] - K r_{\text{inv}}$ to emit `PassiveQuote` with $\text{bid\_skew\_bps} = \max(0, s_{\text{half}} - g_{\text{cont}})$ and $\text{ask\_skew\_bps} = \max(0, s_{\text{half}} + g_{\text{cont}})$.

*(Note: In `Ctx::eval` at `src/application/falsifier_qvi.rs:221-288`, Phase 1 executes strictly taker impulse entries constrained to `req_dir` and risk-reducing/end-of-horizon exits so zero unverified passive queue-priority assumptions enter falsification returns.)*

---

### 3.5 Statistical Falsification Under $M_{\text{cum}} = 302 + 9 = 311$

Implemented in `src/domain/normal_dist.rs` (Cody TOMS 715 `normal_cdf` at lines 15–65 and Acklam + 1-step Halley `normal_inv_cdf` at lines 67–111) and `src/domain/stats.rs:8-285`:

- **Cumulative Trial Accounting (`src/domain/stats.rs:8-13`)**: $M_{\text{prior}} = 302$, $M_{\text{grid}} = 9$, $M_{\text{cum}} = 311$, $\alpha_{\text{FWER}} = 0.01$, $N_{\text{min,clusters}} = 20$, $\text{DSR}_{\text{thresh}} = 0.95$:
  $$t_{\text{crit}, 311} = \Phi^{-1}\!\left(1 - \frac{0.01}{2 \cdot 311}\right) = 4.157646 \qquad \text{(\texttt{t\_crit\_for\_m}, \texttt{src/domain/stats.rs:85-93})}$$
- **UTC Hour Cluster Aggregation (`build_ep` at `src/application/falsifier_qvi.rs:291-328`, `build_scan_report` at `src/application/sim_types.rs:251-299`)**: Every episode (one unique `cluster_hour_utc`) produces a single equal-weighted treatment cluster return $\bar{r}_{\text{treat}, c}$ and control cluster return $\bar{r}_{H_0, c}$ per `(profile, variant)` slot, preventing multi-symbol correlation from inflating $N$.
- **Newey-West Bartlett HAC (`newey_west_hac` at `src/domain/stats.rs:106-141`)**:
  $$L = \min\!\left(\left\lfloor 4 \left(\frac{N}{100}\right)^{2/9} \right\rfloor,\, N - 1\right), \qquad w_\ell = 1 - \frac{\ell}{L + 1}, \qquad e_t = r_t - \bar{r}$$
  $$\widehat{\text{LRV}} = \frac{1}{N} \sum_{t=0}^{N-1} e_t^2 + 2 \sum_{\ell=1}^{L} w_\ell \left(\frac{1}{N}\sum_{t=\ell}^{N-1} e_t e_{t-\ell}\right), \qquad \text{SE}_{\text{HAC}} = \sqrt{\frac{\widehat{\text{LRV}}}{N}}, \qquad t_{\text{HAC}} = \frac{\bar{r}}{\text{SE}_{\text{HAC}}}, \qquad p = 2\Phi(-|t_{\text{HAC}}|)$$
- **Dynamic Holm-Bonferroni (`evaluate_profile_grid` at `src/domain/stats.rs:222-235`)**: Ordering the 9 variants by ascending $p$-value, rank $k \in \{0,\dots,8\}$ tests against $m_{\text{eff}}(k) = \max(311 - k, 1)$ (i.e., $311 \to 303$) with step-down halt on first failure:
  $$|t_{\text{HAC}}| \ge t_{\text{crit}}(m_{\text{eff}}(k), 0.01) \quad \wedge \quad p \le \frac{0.01}{m_{\text{eff}}(k)}$$
- **Deflated Sharpe Ratio & Minimum Track Record (`deflated_sharpe_311` lines 144–168, `n_min_311` lines 171–183, `sr_var_factor` lines 101–103)**:
  $$b(\widehat{\text{SR}}, \hat{\gamma}_3, \hat{\gamma}_4) = 1 - \hat{\gamma}_3 \widehat{\text{SR}} + \frac{\hat{\gamma}_4 + 2}{4} \widehat{\text{SR}}^2, \qquad \widehat{\text{SR}} = \frac{\bar{r}}{s_{\text{bps}}}$$
  $$\widehat{\text{SR}}_0 = \sigma_{\text{SR,cross}} \left[(1 - \gamma_{\text{E}})\Phi^{-1}\!\left(1 - \frac{1}{311}\right) + \gamma_{\text{E}} \Phi^{-1}\!\left(1 - \frac{1}{311 e}\right)\right]$$
  $$\text{DSR}_{311} = \Phi\!\left(\frac{(\widehat{\text{SR}} - \widehat{\text{SR}}_0)\sqrt{N - 1}}{\sqrt{b}}\right), \qquad N_{\min, 311} = \left\lceil 1 + b \left(\frac{t_{\text{crit}, 311}}{\widehat{\text{SR}}}\right)^2 \right\rceil$$
- **Binding-Only Verdict & Structural Falsification Gates (`src/domain/stats.rs:237-253`, `src/application/sim_types.rs:28-50`)**:
  - Only `vip0_rtt50ms` (`rtt_ms = 50`, maker `2.00` bps, taker `5.50` bps) has `is_binding = true`; `vip0_rtt5ms`, `vip0_rtt250ms`, and `diag_zero` always emit `GateVerdict::DiagnosticOnly`.
  - On `vip0_rtt50ms`: `max_abs_drift_e8 != 0` $\implies$ `Fail`; `N < 20` $\implies$ `InsufficientData`; `GateVerdict::Pass` requires ALL of:
    1. `holm_passed == true`
    2. `dsr_311 >= 0.95`
    3. `h0_control_passed == true` (`!h0.is_empty() && h0_t_hac < 2.0 && mean_bps > h0_mean_bps`, line 240)
    4. `mean_bps > 0 && median_bps > 0 && h1_mean_bps > 0 && h2_mean_bps > 0` (split-half stability, lines 243–245).

---

### 3.6 Full Dimensional Analysis Table

| Variable / Symbol | Code Identifier & `file:line` | Physical Unit / Dimension | Scale / Representation & Bounds |
| :--- | :--- | :--- | :--- |
| $\text{SCALE}_{E8}$ | `SCALE_E8` (`src/domain/types.rs:6`) | Dimensionless scale factor | `100_000_000` ($10^8$) in `i128` |
| $\text{BPS\_TO\_E8}$ | `BPS_TO_E8` (`src/domain/types.rs:9`) | E8 rate units per basis point | `10_000` ($10^4$) in `i128` ($1\text{ bp} = 10^{-4}$) |
| $P, P_{\text{mark}}$ | `PriceE8` (`src/domain/types.rs:13`) | $\text{USD} / \text{unit\_base}$ | Fixed-point E8 (`i128 > 0`, $1\text{ USD} = 10^8$) |
| $q, Q$ | `QtyE8` (`src/domain/types.rs:51`) | $\text{unit\_base}$ (signed pos / unsigned fill) | Fixed-point E8 (`i128`, $1\text{ coin} = 10^8$) |
| $N, C, F, CF_{\text{fund}}$ | `NotionalE8` (`src/domain/types.rs:96`) | $\text{USD}$ | Fixed-point E8 (`i128`, $1\text{ USD} = 10^8$) |
| $r_{\text{mkr}}, r_{\text{tkr}}, \text{fr}$ | `RateE8` (`src/domain/types.rs:133`) | Dimensionless fraction | Fixed-point E8 (`i128`, $1\text{ bp} = 10^4$, $100\% = 10^8$) |
| $t_{\text{recv}}, t_{\text{submit}}, t_{\text{rel}}, t_{\text{exec}}$ | `recv_ns`, `submit_ns`, `release_ns`, `exec_ns` (`types.rs:286`, `wire_exec.rs:44-46`) | Nanoseconds ($\text{ns}$) since Unix epoch | `i64`; monotonic $t_{\text{recv}}$; $t_{\text{exec}} \ge t_{\text{rel}} = t_{\text{submit}} + \text{rtt\_ms} \cdot 10^6$ |
| $\text{exch\_ms}, T_{\text{settle}}, \text{rtt\_ms}$ | `exch_ms`, `t_settle_ms`, `rtt_ms` (`types.rs:287`, `qvi_tape_reader.rs:32`, `sim_types.rs:22`) | Milliseconds ($\text{ms}$) | `i64` / `u64` |
| $\Delta t, \tau_{\text{rem}}$ | `dt_sec` (`tim_hawkes.rs:147`), `tau_rem_sec` (`qvi_controller.rs:36`) | Seconds ($\text{s}$) | `f64 >= 0.0` |
| $\mu_\pm, \alpha_{\cdot}, \beta_k, \kappa_k, \lambda_\pm$ | `TimHawkesParams`, `HawkesTimState` (`tim_hawkes.rs:8-119`) | $\text{s}^{-1}$ (event arrival / decay rate) | `f64 > 0` (baselines/decays) or `>= 0` (excitations) |
| $R_{\pm, k}$ | `r_pos_fast`, `r_neg_fast`, etc. (`tim_hawkes.rs:104-107`) | Dimensionless Hawkes count state | `f64 >= 0` |
| $\rho_t$ | `rho_t` (`tim_hawkes.rs:112, 236-240`) | Dimensionless branching / endogeneity ratio | `f64` in $[0, 1)$ when subcritical |
| $d\rho/dt$ | `drho_dt` (`tim_hawkes.rs:113, 215-221`) | $\text{s}^{-1}$ | `f64` |
| $V_n, V_{\text{ref}}$ | `notional_usd` (`tim_hawkes.rs:170`), `v_ref_usd` (`tim_hawkes.rs:21`) | $\text{USD}$ | `f64 > 0` (default $V_{\text{ref}} = 10{,}000\text{ USD}$) |
| $c_f, c_s, c_{\text{lead}}, I_{\cdot}, E_{\text{mech}}$ | `tim_c_*`, `i_trans`, `i_perm_lead`, `e_mech` (`tim_hawkes.rs:17-23, 114-118`) | $\text{bps}$ ($10^{-4}$ fractional price move) | `f64`; $\beta_{\text{lead}}$ is dimensionless |
| $\mathbb{E}[\alpha], s_{\text{half}}, \text{impact}, c_{\text{tkr}}, c_{\text{mkr}}, g_{\text{eff}}, c_{\text{as}}$ | `QviMarketInput`, `QviDecision` (`qvi_controller.rs:29-62`) | $\text{bps}$ | `f64` (`half_spread`, `l2_impact`, fees $\ge 0$) |
| $\sigma_{\text{bps}}$ | `sigma_bps` (`qvi_controller.rs:35`, `falsifier_qvi.rs:180`) | $\text{bps} \cdot \text{s}^{-1/2}$ (annualized/per-$\sqrt{\text{s}}$ vol) | `f64` clamped to $[1.0, 200.0]$ |
| $\gamma_{\text{risk}}$ | `gamma_risk` (`qvi_controller.rs:8`) | $\text{bps}^{-1}$ (or $\text{bps}^{-1}\cdot\text{s}^{0}$ paired with $\sigma_{\text{bps}}^2 \tau_{\text{rem}}$) | `f64 >= 0` (default `0.0005`; makes $\gamma \sigma^2 \tau r_{\text{inv}}$ have unit $\text{bps}$) |
| $k_{\text{as}}, k_{\text{as,drift}}$ | `adverse_sel_k`, `adverse_sel_drift_k` (`qvi_controller.rs:9-10`) | $\text{bps}$ (for $k_{\text{as}}$), $\text{bps}\cdot\text{s}$ (for $k_{\text{as,drift}}$) | `f64 >= 0` (defaults `1.5`, `0.5`) |
| $r_{\text{inv}}$ | `inventory_ratio` (`qvi_controller.rs:37`, `falsifier_qvi.rs:244`) | Dimensionless signed inventory multiple | Signed `f64` ($q \cdot P_{\text{mid}} / N_{\text{order}}$) |
| $\bar{r}, \text{med}, s, \text{SE}_{\text{HAC}}$ | `NeweyWestResult` (`stats.rs:31-34`) | $\text{bps}$ (per cluster notional return) | `f64` |
| $t_{\text{HAC}}, t_{\text{crit}}, \widehat{\text{SR}}, \hat{\gamma}_3, \hat{\gamma}_4, \text{DSR}_{311}, p$ | `VariantStatsReport` (`stats.rs:64-79`) | Dimensionless | `f64` ($p, \text{DSR}_{311} \in [0, 1]$) |
| $N, L, M_{\text{cum}}, N_{\min, 311}$ | `n_clusters`, `bartlett_lag`, `M_CUM`, `n_min_311` (`stats.rs:10, 58-59, 80`) | Count (dimensionless integer) | `usize` / `u64` |

---

## 4. JSONL v1 Schema, `manifest.json` v1 & Recorder Fail-Closed State Matrix

### 4.1 JSONL v1 Envelope & All 7 `kind` Payloads

Emitted by `EpisodeRecorder.emit_event` (`scripts/record_qvi_funding_l2.py:620-641`), validated by `audit_qvi_tape.py` (`scripts/audit_qvi_tape.py:83-148, 369-408`), and deserialized in Rust via `TapeEvent` + `TapePayload` (`src/domain/types.rs:284-341`):

```json
{"v":1,"recv_ns":1796313600000123456,"exch_ms":1796313600000,"venue":"bybit","symbol":"SOLUSDT","kind":"...","payload":{...}}
```

| `kind` | `venue` / Source Stream | Exact `payload` JSON Schema | Critical Microstructure / Parsing Semantics |
| :--- | :--- | :--- | :--- |
| `l2_snapshot` | `bybit` (`orderbook.50.{SYM}`, `type=="snapshot"`) | `{"seq":u64,"u":u64,"bids":[[p_e8,q_e8],...],"asks":[[p_e8,q_e8],...]}` | Full Top-50 snapshot reset (`record_qvi_funding_l2.py:655-671`, `types.rs:298-303`) |
| `l2_delta` | `bybit` (`orderbook.50.{SYM}`, `type=="delta"`) | `{"seq":u64,"u":u64,"bids":[[p_e8,q_e8],...],"asks":[[p_e8,q_e8],...]}` | Incremental update; `q_e8 == 0` deletes level (`record_qvi_funding_l2.py:553-563`, `orderbook_l2.rs:226-230`) |
| `trade` | `bybit` (`publicTrade.{SYM}`) | `{"price_e8":i64,"qty_e8":i64,"side":"buy"\|"sell","trade_id":str}` | Aggressive taker side `"Buy"` $\to$ `"buy"`, else `"sell"` (`record_qvi_funding_l2.py:673-690`) |
| `ticker` | `bybit` (`tickers.{SYM}`) | `{"mark_price_e8":i64\|null,"index_price_e8":i64\|null,"funding_rate_e8":i64\|null,"next_funding_time_ms":i64\|null,"open_interest_e8":i64\|null}` | Emitted only if at least one field is non-null (`record_qvi_funding_l2.py:692-722`) |
| `liquidation` | `bybit` (`allLiquidation.{SYM}`) | `{"price_e8":i64,"qty_e8":i64,"side":"buy"\|"sell"}` | **Bybit Liquidation Side Semantics**: Bybit reports the *liquidated position's* side (`"Buy"` = liquidated Long $\implies$ market sell flow; `"Sell"` = liquidated Short $\implies$ market buy flow). Recorder stores raw side (`record_qvi_funding_l2.py:724-743`); `HawkesTimState::on_liquidation` inverts via `side.opposite()` (`src/domain/tim_hawkes.rs:206-213`). |
| `binance_book_ticker` | `binance` (`{sym}@bookTicker`) | `{"bid_price_e8":i64,"bid_qty_e8":i64,"ask_price_e8":i64,"ask_qty_e8":i64,"update_id":u64}` | Best BBO cross-venue timestamped quote (`record_qvi_funding_l2.py:757-765`) |
| `binance_agg_trade` | `binance` (`{sym}@aggTrade`) | `{"price_e8":i64,"qty_e8":i64,"side":"buy"\|"sell","agg_id":u64}` | **Binance `m -> side` Mapping**: `m` = is buyer maker (`true` $\implies$ `"sell"` aggressor; `false` $\implies$ `"buy"` aggressor, `record_qvi_funding_l2.py:766-774`). |

*(All string-encoded decimal prices, quantities, and funding rates are parsed into exact E8 integers via `decimal.Decimal` with `ROUND_HALF_UP` at `scripts/record_qvi_funding_l2.py:43-62`, preventing binary float drift.)*

---

### 4.2 `manifest.json` v1 Schema & Symbol Selection Rules

Constructed atomically (`tempfile.mkstemp` $\to$ `os.fsync` $\to$ `os.replace`) by `_finalize_manifest` (`scripts/record_qvi_funding_l2.py:915-963`) and parsed in Rust by `EpisodeManifest` / `SymbolManifest` (`src/infrastructure/qvi_tape_reader.rs:28-57`):

- **Top-Level Fields**: `schema_version` (`1`), `episode_id` (`YYYYMMDD_HHMMZ`), `cluster_hour_utc` (`ISO-8601 UTC`), `t_settle_ms`, `window_start_ms` (`t_settle_ms - 360_000`), `window_end_ms` (`t_settle_ms + 600_000`), `tape_file` (`"events.jsonl.gz"`), `sha256` (64-char lowercase hex of compressed tape), `event_count`, `max_clock_skew_ms`, `symbols` (non-empty list).
- **Per-Symbol `SymbolManifest` Fields**: `symbol`, `funding_interval_hours`, `predicted_fr`, `predicted_fr_e8`, `settled_fr` (`float|null`), `settled_fr_e8` (`i64|null`), `mark_price_settle_e8` (`i64|null`, latest pre-settlement mark price or earliest post-settlement fallback), `is_control` (`bool`), `is_anchor_btc` (`bool`), `l2_corrupted` (`bool`), `l2_gap_count` (`u64`), `has_binance_oracle` (`bool`).
- **Universe Selection (`select_episode_symbols`, `scripts/record_qvi_funding_l2.py:440-531`)**: Filters Bybit `LinearPerpetual` + `Trading` `*USDT` contracts; attaches `BTCUSDT` (`is_anchor_btc=true`, excluded from treatment returns unless `is_control` at `falsifier_qvi.rs:44`); for contracts with `|nextFundingTime - next_hour_ms| <= 1000`, selects up to `max_treatments` (default `6`) treatments where `|predicted_fr_e8| >= fr_threshold_e8` (`120_000` = `12.0` bps) sorted by `(-|predicted_fr_e8|, -turnover24h, symbol)` and up to `max_controls=2` highest-24h-turnover controls where `|predicted_fr_e8| <= 10_000` (`1.0` bp). Post-recording, `_reconcile_settled_funding` (`record_qvi_funding_l2.py:905-944`) queries `/v5/market/funding/history` (`limit=10`, 3 attempts) matching `|fundingRateTimestamp - t_settle_ms| <= 2000`.

---

### 4.3 Complete Fail-Closed State Matrix

| Layer / Component | Fault / Edge Condition | Fail-Closed Action & Code Location |
| :--- | :--- | :--- |
| **Recorder (`record_qvi_funding_l2.py`)** | Zero treatment symbols $\ge$ threshold | Episode skipped cleanly without writing incomplete tape (`:1249-1251, :1330-1333`) |
| **Recorder (`record_qvi_funding_l2.py`)** | Free disk `< --min-free-disk-gib` (`3.0 GiB` default) pre-episode or mid-episode | Skips episode cleanly before creation (`:1199-1211, :1269-1276`) or halts `_timer_stop`/`emit_event` (`:642-682, :901`) flushing `.jsonl.gz` and atomic `manifest.json` |
| **Recorder (`record_qvi_funding_l2.py`)** | Binance `exchangeInfo` HTTP failure | Logs warning, sets `has_binance_oracle=false` for all symbols, continues Bybit capture (`:386-400`) |
| **Recorder (`record_qvi_funding_l2.py`)** | WebSocket drop / handshake error | Closes socket cleanly, reconnects with exponential backoff $1\text{s} \to 2\text{s} \to 4\text{s} \to 5\text{s}$ (`:808-895`) |
| **Recorder (`L2ContinuityTracker`)** | Missing snapshot, $u \ne u_{\text{last}}+1$, $\text{seq} < \text{seq}_{\text{last}}$, or crossed book inside $[T_{\text{settle}}-30\text{s}, T_{\text{settle}}+180\text{s}]$ | Sets `corrupted=True`, increments `gap_count`, persists `l2_corrupted=true` into `manifest.json` (`:534-591`) |
| **Recorder (`_reconcile_settled_funding`)** | Funding history REST unavailable or timestamp mismatch (or `--smoke-seconds`) | Leaves `settled_fr = None`, `settled_fr_e8 = None` instead of substituting predicted FR (`:905-943`) |
| **Auditor (`audit_qvi_tape.py`)** | Missing/invalid manifest key, `schema_version != 1`, path traversal in `tape_file` | Marks episode `FAIL` immediately, returns exit code `1` (`:215-294, :324-327`) |
| **Auditor (`audit_qvi_tape.py`)** | `sha256` mismatch, `event_count` mismatch, `recv_ns` regression, skew $> 2000\text{ ms}$, bad payload, or false-negative `l2_corrupted` | Appends forensic error, forces `status = "FAIL"`, returns exit code `1` (`:329-468, :535`) |
| **Tape Reader (`qvi_tape_reader.rs`)** | `schema_version != 1`, traversal `tape_file`, `sha256` mismatch, non-zero `gzip`/`python` exit, `ev.v != 1`, or `recv_ns < prev_recv_ns` | Aborts with `UnsupportedSchemaVersion`, `MissingManifestField`, `Sha256Mismatch`, `TapeDecompression`, or `NonMonotonicTimestamp` (`:150-269`) |
| **L2 Book (`orderbook_l2.rs`)** | Uninitialized delta, $u \ne u_{\text{last}}+1$, $\text{seq} < \text{seq}_{\text{last}}$, or $\text{best\_bid} \ge \text{best\_ask}$ | Permanently marks `corrupted = true` (`L2SequenceGap`, `CrossedOrderBook`, `CorruptedBook`), rejects subsequent BBO/VWAP queries (`:69-172`) |
| **Wire Exec & Simulator (`wire_exec.rs`, `falsifier_qvi.rs`)** | L2 book gap/corruption during critical window or open position, or `sweep.depth_exhausted` at fill/EOF close | `drain_ready` returns `EmptyOrderBook`; simulator invalidates slot/symbol cleanly (`inv(sym)`) while halting globally on any `AccountingDrift` or `ArithmeticOverflow` (`wire_exec.rs:128-136`, `falsifier_qvi.rs:166-171, 212-217`) |
| **Ledger (`ledger.rs`, `fees.rs`)** | Non-positive price/qty, negative cash/fee rate, `i128` overflow, or $|d_{\text{cf}}| + |d_{\text{pnl}}| \ne 0$ | Returns `InvalidPrice`, `InvalidQuantity`, `InvalidFeeRate`, `ArithmeticOverflow`, or `AccountingDrift` (`fees.rs:18-58`, `ledger.rs:68-76, 164-187`) |
| **QVI & Stats (`qvi_controller.rs`, `stats.rs`)** | NaN/Inf/negative input; $\rho_t \ge 0.85$; S1 $d\rho/dt \ge 0$; non-binding profile; `drift != 0`; $N < 20$; failed $H_0$/DSR/Holm/H1-H2 | Controller emits `Cancel(...)` or blocks non-reducing entry; stats forces `DiagnosticOnly` (`!is_binding`), `Fail`, or `InsufficientData` (`qvi_controller.rs:95-177`, `stats.rs:247-253`) |

---

## 5. Raw Unedited Gate Outputs & CLI E2E Verification

### 5.1 Gates 1–5 & Post-Patch Test Output (12/12 PASS)

**Gate 1 (`cargo fmt --all -- --check`):**
```text
EXIT_GATE_1=0
```

**Gate 2 (`$env:CARGO_BUILD_JOBS = "2"; cargo clippy --all-targets --all-features -- -D warnings -W unreachable_pub`):**
```text
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.15s
EXIT_GATE_2=0
```

**Gate 3 (`$env:CARGO_BUILD_JOBS = "2"; cargo test --all-targets -- --nocapture`):**
```text
    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.17s
     Running unittests src\lib.rs (target\debug\deps\vortex_qvi-1146c77a38dcb2b3.exe)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

     Running unittests src\main.rs (target\debug\deps\vortex_qvi-4c142905bb6a8708.exe)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

     Running tests\qvi_causality_e2e_tests.rs (target\debug\deps\qvi_causality_e2e_tests-71c75125ec24dfa2.exe)

running 6 tests
test test_l2_gap_in_critical_window_fail_closed ... ok
test test_causal_wire_latency_50ms_and_250ms ... ok
test test_s1_blocks_impulsive_entry_during_supercritical_or_accelerating_hawkes ... ok
test test_zero_look_ahead_bit_for_bit ... ok
test test_python_rust_jsonl_parity_and_cli_e2e ... ok
test test_python_recorder_offline_smoke ... ok

test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.60s

     Running tests\qvi_math_and_ledger_tests.rs (target\debug\deps\qvi_math_and_ledger_tests-0a85661457738831.exe)

running 6 tests
test test_funding_4_quadrants_and_zero_drift ... ok
test test_hawkes_tim_analytic_closed_form ... ok
test test_qvi_controller_impulsive_boundary_and_cancels ... ok
test test_qvi_quadratic_inventory_no_instant_churn ... ok
test test_l2_5level_vwap_crossed_and_exhaustion ... ok
test test_stats_utc_clustering_tcrit311_and_binding_gates ... ok

test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s

EXIT_GATE_3=0
```

**Gate 4 & Gate 5 (`Cargo.toml` 3-dep audit, line limits, `py_compile`, forbidden tokens, UTF-8 no-BOM + LF-only):**
```text
GATE4_MAX_SRC=341 (src/domain/types.rs) CLI_LINES=41 DEPS=['serde', 'serde_json', 'thiserror']
GATE5_FORBIDDEN=0 GATE6_FILES_CLEAN=34
```
*(Every file in the repository passed `utf8=True`, `bom=False`, `crlf=False`.)*

### 5.2 P0-3 Forensic Audit & Post-Patch Unambiguous CLI E2E Verification (`20261203_1600Z`)

**P0-3 Root Cause Diagnosis:**
1. **Report Transcription Artifact (`13.950` vs `24.950`)**: The prior report line 491 contained a copy-paste typo (`13.950`) where the actual pre-patch `diag_zero` CLI stdout for `S3_180s` was `24.950` (confirmed directly in session command logs).
2. **Sparse-Fixture Latency Boundary Artifact (`36.000 bps` jump on `S3_10s`/`S3_60s`)**: In the earlier E2E fixture, the only pre-settle `L2Delta` inside `[-60s, 0s]` arrived at `-10s` (`S3_10s`/`S3_60s` start) and the next L2 tick did not arrive until `+10s`. Consequently `diag_zero` (`rtt=0`) filled before `T_settle` (`+24.950 bps`), whereas `rtt > 0` profiles held pending entries in `WireExecQueue` until `+10s`, missing the `+25 bps` funding settlement and paying `11.0 bps` VIP-0 fees + `0.05 bps` spread (`-11.050 bps`, delta = `36.000 bps`). No bug existed in Rust fee application or `DiagZero` execution.
3. **Unambiguous Proof**: With dense pre-settle L2 ticks (`-190s`, `-175s`, `-55s`, `-8s`, `-5s`, `-2s`, all `> 1s` before `T_settle`) and post-settle ticks (`+5s`, `+10s`), `S3_10s`, `S3_60s`, and `S3_180s` all enter pre-settle and exit post-settle at identical prices across all 4 profiles, yielding exact `diag_zero - vip0_rtt50ms = 24.001 - 13.001 = +11.000 bps` (`GLOBAL_MAX_ABS_DRIFT_E8=0`, also enforced in `test_python_rust_jsonl_parity_and_cli_e2e`).

**`AUDIT_QVI_TAPE` (`python scripts/audit_qvi_tape.py`):**
```text
[PASS] 20261203_1600Z events=40/40 skew_max=2ms settled_fr=4/4
  - SOLUSDT: settled_ready=True l2_corrupted=False crit_gaps=0 oracle=True
  - BTCUSDT: settled_ready=True l2_corrupted=False crit_gaps=0 oracle=False
  - ETHUSDT: settled_ready=True l2_corrupted=False crit_gaps=0 oracle=False
  - XRPUSDT: settled_ready=True l2_corrupted=False crit_gaps=0 oracle=False
EXIT_AUDIT_TAPE=0
```

**`vortex-qvi.exe chassis-info`:**
```text
ENGINE=VORTEX-QVI VERSION=0.1.0
SCALE_E8=100000000 VIP0_MAKER_BPS=2.00 VIP0_TAKER_BPS=5.50
M_PRIOR=302 M_GRID=9 M_CUM=311 ALPHA_FWER=0.0100 T_CRIT_311=4.157646
MIN_CLUSTERS_FOR_PASS=20 DSR_PASS_THRESHOLD=0.95
PROFILES:
  - vip0_rtt50ms rtt_ms=50 maker_bps=2.00 taker_bps=5.50 is_binding=true
  - vip0_rtt5ms rtt_ms=5 maker_bps=2.00 taker_bps=5.50 is_binding=false
  - vip0_rtt250ms rtt_ms=250 maker_bps=2.00 taker_bps=5.50 is_binding=false
  - diag_zero rtt_ms=0 maker_bps=0.00 taker_bps=0.00 is_binding=false
GRID_VARIANTS (9):
  - S1_30s (S1PostSettleTimRebound, 30s)
  - S1_90s (S1PostSettleTimRebound, 90s)
  - S1_180s (S1PostSettleTimRebound, 180s)
  - S2_5s (S2PostSettleMomentumSweep, 5s)
  - S2_15s (S2PostSettleMomentumSweep, 15s)
  - S2_60s (S2PostSettleMomentumSweep, 60s)
  - S3_10s (S3PreSettleFundingHarvest, 10s)
  - S3_60s (S3PreSettleFundingHarvest, 60s)
  - S3_180s (S3PreSettleFundingHarvest, 180s)
EXIT_CHASSIS=0
```

**`vortex-qvi.exe scan-qvi-funding` (Verbatim Post-Patch E2E Output):**
```text
GLOBAL_MAX_ABS_DRIFT_E8=0
EPISODES_SCANNED=1 VALID_TREATMENT_CLUSTERS=1 VALID_CONTROL_CLUSTERS=1 BINDING_ANY_PASS=false

PROFILE=vip0_rtt50ms rtt_ms=50 is_binding=true max_abs_drift_e8=0
  VARIANT      N  MEAN_BPS   MED_BPS    T_HAC    T_CRIT DSR_311 N_MIN_311     H0_T VERDICT         
  S1_30s       1     0.000     0.000    0.000    4.1576  0.0000       INF    0.000 InsufficientData
  S1_90s       1     0.000     0.000    0.000    4.1569  0.0000       INF    0.000 InsufficientData
  S1_180s      1     0.000     0.000    0.000    4.1562  0.0000       INF    0.000 InsufficientData
  S2_5s        1     0.000     0.000    0.000    4.1554  0.0000       INF    0.000 InsufficientData
  S2_15s       1     0.000     0.000    0.000    4.1547  0.0000       INF    0.000 InsufficientData
  S2_60s       1     0.000     0.000    0.000    4.1539  0.0000       INF    0.000 InsufficientData
  S3_10s       1    13.001    13.001    0.000    4.1532  0.0000       INF    0.000 InsufficientData
  S3_60s       1    13.001    13.001    0.000    4.1524  0.0000       INF    0.000 InsufficientData
  S3_180s      1    13.001    13.001    0.000    4.1517  0.0000       INF    0.000 InsufficientData

PROFILE=vip0_rtt5ms rtt_ms=5 is_binding=false max_abs_drift_e8=0
  VARIANT      N  MEAN_BPS   MED_BPS    T_HAC    T_CRIT DSR_311 N_MIN_311     H0_T VERDICT         
  S1_30s       1     0.000     0.000    0.000    4.1576  0.0000       INF    0.000 DiagnosticOnly
  S1_90s       1     0.000     0.000    0.000    4.1569  0.0000       INF    0.000 DiagnosticOnly
  S1_180s      1     0.000     0.000    0.000    4.1562  0.0000       INF    0.000 DiagnosticOnly
  S2_5s        1     0.000     0.000    0.000    4.1554  0.0000       INF    0.000 DiagnosticOnly
  S2_15s       1     0.000     0.000    0.000    4.1547  0.0000       INF    0.000 DiagnosticOnly
  S2_60s       1     0.000     0.000    0.000    4.1539  0.0000       INF    0.000 DiagnosticOnly
  S3_10s       1    13.001    13.001    0.000    4.1532  0.0000       INF    0.000 DiagnosticOnly
  S3_60s       1    13.001    13.001    0.000    4.1524  0.0000       INF    0.000 DiagnosticOnly
  S3_180s      1    13.001    13.001    0.000    4.1517  0.0000       INF    0.000 DiagnosticOnly

PROFILE=vip0_rtt250ms rtt_ms=250 is_binding=false max_abs_drift_e8=0
  VARIANT      N  MEAN_BPS   MED_BPS    T_HAC    T_CRIT DSR_311 N_MIN_311     H0_T VERDICT         
  S1_30s       1     0.000     0.000    0.000    4.1576  0.0000       INF    0.000 DiagnosticOnly
  S1_90s       1     0.000     0.000    0.000    4.1569  0.0000       INF    0.000 DiagnosticOnly
  S1_180s      1     0.000     0.000    0.000    4.1562  0.0000       INF    0.000 DiagnosticOnly
  S2_5s        1     0.000     0.000    0.000    4.1554  0.0000       INF    0.000 DiagnosticOnly
  S2_15s       1     0.000     0.000    0.000    4.1547  0.0000       INF    0.000 DiagnosticOnly
  S2_60s       1     0.000     0.000    0.000    4.1539  0.0000       INF    0.000 DiagnosticOnly
  S3_10s       1    13.001    13.001    0.000    4.1532  0.0000       INF    0.000 DiagnosticOnly
  S3_60s       1    13.001    13.001    0.000    4.1524  0.0000       INF    0.000 DiagnosticOnly
  S3_180s      1    13.001    13.001    0.000    4.1517  0.0000       INF    0.000 DiagnosticOnly

PROFILE=diag_zero rtt_ms=0 is_binding=false max_abs_drift_e8=0
  VARIANT      N  MEAN_BPS   MED_BPS    T_HAC    T_CRIT DSR_311 N_MIN_311     H0_T VERDICT         
  S1_30s       1    -1.000    -1.000    0.000    4.1576  0.0000       INF    0.000 DiagnosticOnly
  S1_90s       1    -1.000    -1.000    0.000    4.1569  0.0000       INF    0.000 DiagnosticOnly
  S1_180s      1    -1.000    -1.000    0.000    4.1562  0.0000       INF    0.000 DiagnosticOnly
  S2_5s        1     0.000     0.000    0.000    4.1554  0.0000       INF    0.000 DiagnosticOnly
  S2_15s       1    -1.000    -1.000    0.000    4.1547  0.0000       INF    0.000 DiagnosticOnly
  S2_60s       1    -1.000    -1.000    0.000    4.1539  0.0000       INF    0.000 DiagnosticOnly
  S3_10s       1    24.001    24.001    0.000    4.1532  0.0000       INF    0.000 DiagnosticOnly
  S3_60s       1    24.001    24.001    0.000    4.1524  0.0000       INF    0.000 DiagnosticOnly
  S3_180s      1    24.001    24.001    0.000    4.1517  0.0000       INF    0.000 DiagnosticOnly
EXIT_SCAN=0
```

---

## 6. Exact `sniper-tokio` Deployment Protocol (14–30 Day Real L2 Capture)

All Phase 0 recording scripts require **Python >= 3.10 standard library only** (zero `pip` packages, zero Rust toolchain required on `sniper-tokio`, zero API credentials).

### Step 1: Host Preparation & Clock Sync Check

On `sniper-tokio`, verify Python >= 3.10, NTP clock discipline (must stay well within the auditor's `2000 ms` `max_clock_skew_ms` threshold), and create the target directory:

```bash
python3 --version
timedatectl status
sudo mkdir -p /opt/vortex-qvi/scripts /var/lib/vortex-qvi/tapes
sudo chown -R "$USER":"$USER" /opt/vortex-qvi /var/lib/vortex-qvi
```

Copy `scripts/record_qvi_funding_l2.py` and `scripts/audit_qvi_tape.py` to `/opt/vortex-qvi/scripts/` and syntax-check:

```bash
python3 -m py_compile /opt/vortex-qvi/scripts/record_qvi_funding_l2.py /opt/vortex-qvi/scripts/audit_qvi_tape.py
```

### Step 2: Live Dry-Run Discovery Check

Confirm Bybit REST discovery (`api.bybit.com/v5/market/tickers` and `instruments-info`) and bounded threshold selection (`12.0 bps` = `120_000 E8`, `--max-treatments 6`) succeed:

```bash
python3 /opt/vortex-qvi/scripts/record_qvi_funding_l2.py --dry-run-discovery --fr-threshold-bps 12.0 --max-treatments 6
```

Verify the printed JSON includes `"fr_threshold_e8": 120000`, `"max_treatments": 6`, `"cluster_hour_utc"`, `"treatment_count"`, and `"symbols"` (with `BTCUSDT` marked `is_anchor_btc: true` and up to 2 controls marked `is_control: true`).

### Step 3: Live 30-Second Smoke Capture & Streaming Audit

Run an immediate 30-second live WebSocket capture across Bybit + Binance into a scratch smoke directory and verify with `audit_qvi_tape.py`:

```bash
python3 /opt/vortex-qvi/scripts/record_qvi_funding_l2.py \
  --out-dir /tmp/vortex-smoke \
  --smoke-seconds 30 \
  --max-treatments 6 \
  --min-free-disk-gib 3.0

python3 /opt/vortex-qvi/scripts/audit_qvi_tape.py /tmp/vortex-smoke
```

Expected smoke output: `[PASS] smoke_...`, `crit_gaps=0`, `skew_max < 2000ms`, exit code `0` (note `settled_fr=0/N` is expected during `--smoke-seconds` because `is_smoke=True` intentionally skips post-settlement REST funding-history reconciliation at `scripts/record_qvi_funding_l2.py:905-907`). Clean up `/tmp/vortex-smoke` once verified.

### Step 4: Persistent 14–30 Day Daemon Deployment

In daemon mode (`--daemon`), the recorder wakes `7 minutes` before each UTC hour (`DISCOVERY_LEAD_MS = 420_000`), enforces `--min-free-disk-gib 3.0` prior to and every `15 s` / `1000` events during recording, caps treatment symbols at `--max-treatments 6`, skips hours with zero qualifying treatment symbols (`|predicted_fr| >= 12.0 bps`), and captures `[T_settle - 6 min, T_settle + 10 min]` (`16 minutes` = `960 s` per episode) followed by `/v5/market/funding/history` reconciliation and atomic `manifest.json` sealing.

**Option A — `systemd` Service Unit (`/etc/systemd/system/vortex-qvi-recorder.service`):**

```ini
[Unit]
Description=VORTEX-QVI Event-Gated Bybit+Binance L2 Funding Recorder
After=network-online.target time-sync.target
Wants=network-online.target

[Service]
Type=simple
User=ubuntu
Group=ubuntu
Nice=10
IOSchedulingClass=idle
MemoryMax=256M
WorkingDirectory=/var/lib/vortex-qvi
ExecStart=/usr/bin/python3 -u /opt/vortex-qvi/scripts/record_qvi_funding_l2.py --out-dir /var/lib/vortex-qvi/tapes --daemon --fr-threshold-bps 12.0 --max-treatments 6 --min-free-disk-gib 3.0
Restart=on-failure
RestartSec=10
KillSignal=SIGTERM
TimeoutStopSec=30
StandardOutput=journal
StandardError=journal

[Install]
WantedBy=multi-user.target
```

Enable and monitor:

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now vortex-qvi-recorder.service
journalctl -u vortex-qvi-recorder.service -f
```

**Option B — Detached `tmux` Session (Alternative):**

```bash
tmux new -d -s vortex-qvi \
  "nice -n 10 ionice -c3 python3 -u /opt/vortex-qvi/scripts/record_qvi_funding_l2.py --out-dir /var/lib/vortex-qvi/tapes --daemon --fr-threshold-bps 12.0 --max-treatments 6 --min-free-disk-gib 3.0 2>&1 | tee -a /var/lib/vortex-qvi/recorder.log"
```

### Step 5: Disk Budget Calculation for `12 GiB` Free on `/` (`3.0 GiB` Hard Floor)

Each recorded episode streams a `960 s` window (`T_settle - 360 s` to `T_settle + 600 s`) with `gzip` level `6` (`scripts/record_qvi_funding_l2.py:995`) across at most **`9` symbols** (`<= 6` treatments + `BTCUSDT` + `<= 2` controls):

- **Host Storage Constraint (`sniper-tokio`)**: Root partition `/` holds **`12 GiB` free**. With `--min-free-disk-gib 3.0` enforced before every episode and every `15 s` / `1000` events (`get_free_disk_gib`, `has_sufficient_disk`, `_check_disk_guard`), the maximum usable tape capture budget is **`9.0 GiB`**, leaving `>= 3.0 GiB` permanently reserved for OS, systemd journals, and trading infrastructure.
- **Bounded Per-Episode Compressed Size (`--max-treatments 6`)**: `20–90` events/s across `4–9` symbols yields `~30–140 MB` raw JSONL, compressing `8x–12x` under `gzip -6` to **`~4–15 MB` per episode** (`~20–25 MB` worst-case burst).
- **14–30 Day Horizon Totals vs `9.0 GiB` Usable Budget**:
  - **Typical event-gated cadence (`3–8` episodes/day)**:
    - 14 days (`42–112` episodes @ `5–15 MB`): **`0.21 GB – 1.68 GB`** (fits easily; `> 7 GiB` headroom)
    - 30 days (`90–240` episodes @ `5–15 MB`): **`0.45 GB – 3.60 GB`** (fits comfortably within `9.0 GiB` usable cap)
  - **Heavy market dislocation (`12` episodes/day @ `20 MB` max capped)**:
    - 30 days (`360` episodes): **`~7.20 GB`** (still fits inside `9.0 GiB`; any overshoot triggers `--min-free-disk-gib 3.0` auto-skip / clean close).
- **Weekly Hygiene**: Run `df -h /var/lib/vortex-qvi/tapes` weekly and `rsync --remove-source-files` verified episodes if approaching the `3.0 GiB` safety reserve.

### Step 6: Periodic Tape Audits, Sync & Offline Falsification (`N >= 20` Clusters)

1. **Daily Audit on `sniper-tokio`** (monitors valid settled treatment cluster accumulation):
   ```bash
   python3 /opt/vortex-qvi/scripts/audit_qvi_tape.py /var/lib/vortex-qvi/tapes --json > /var/lib/vortex-qvi/audit_latest.json
   ```
   Check that `status == "PASS"` and count episodes containing at least one symbol with `settled_fr_ready == true && l2_corrupted == false && !is_control && !is_anchor_btc`.

2. **Safe Sync to Evaluation Workstation** (sync only finalized episode folders containing `manifest.json`; exclude active temp files):
   ```bash
   rsync -av --partial --exclude='.manifest_*.tmp' <user>@sniper-tokio:/var/lib/vortex-qvi/tapes/ ./tapes/
   ```

3. **Offline Verification & Statistical Gate Evaluation (once `VALID_TREATMENT_CLUSTERS >= 20`)**:
   On the evaluation host inside `D:\Desarrollo\VORTEX-QVI`:
   ```powershell
   $env:CARGO_BUILD_JOBS = "2"
   python scripts\audit_qvi_tape.py .\tapes
   cargo build --release
   .\target\release\vortex-qvi.exe scan-qvi-funding --tapes .\tapes
   .\target\release\vortex-qvi.exe scan-qvi-funding --tapes .\tapes --json > scan_report_final.json
   ```
   Confirm `GLOBAL_MAX_ABS_DRIFT_E8=0`, confirm `VALID_TREATMENT_CLUSTERS >= 20`, and read `BINDING_ANY_PASS` from `PROFILE=vip0_rtt50ms` (`is_binding=true`) across all 9 variants. Any variant failing Holm-311 (`T_CRIT_311 = 4.157646`), `DSR_311 >= 0.95`, `H0_T < 2.0`, or split-half (`H1`, `H2`) positivity is strictly falsified (`GateVerdict::Fail`) with zero post-hoc parameter tuning.

---

## 7. Addendum — Phase 0.2 Micro-Patch (Binance Split Streams, BBO Dedup & Metadata Skew)

Live verification on `sniper-tokio` identified three Phase 0 operational edge conditions that were patched strictly in `scripts/`, `tests/qvi_causality_e2e_tests.rs`, and `DOCS/` (zero edits to `src/` or `Cargo.toml`; `manifest.json` v1 schema preserved untouched):

1. **Split Binance Futures WebSocket Endpoints (`scripts/record_qvi_funding_l2.py`)**:
   - The unified `wss://fstream.binance.com/stream?streams=...` endpoint returned `0` events for `@aggTrade`. Live probe confirmed Binance Futures requires two dedicated endpoints:
     - `BINANCE_WS_PUBLIC_BASE = "wss://fstream.binance.com/public/stream?streams="` (subscribes `@bookTicker`)
     - `BINANCE_WS_MARKET_BASE = "wss://fstream.binance.com/market/stream?streams="` (subscribes `@aggTrade`, verified `307 evt / 4s` on `BTCUSDT`)
   - `_run_binance_bbo_ws` and `_run_binance_agg_ws` run as independent parallel `asyncio` tasks via `_run_binance_stream_loop`, each maintaining isolated exponential reconnect backoff ($1\text{s} \to 2\text{s} \to 4\text{s} \to 5\text{s}$).
2. **Lossless-Price `binance_book_ticker` Deduplication & Lossless `@aggTrade`**:
   - Unfiltered `binance_book_ticker` emitted `~1,700 msg/s` (`~64 MB` per 16-minute episode). `_handle_binance_message` now emits immediately on any change in `(bid_price_e8, ask_price_e8)` per symbol while throttling same-price quantity-only updates to at most 1 heartbeat per `--bbo-qty-throttle-ms` (`250 ms` default; `0` disables throttling).
   - `aggTrade` (`binance_agg_trade`) never undergoes filtering or throttling (`100%` lossless for $I_{\text{perm,lead}}$).
3. **Real-Time vs. Throttled Metadata Clock-Skew Separation (`record_qvi_funding_l2.py` & `audit_qvi_tape.py`)**:
   - Bybit's throttled `ticker` metadata stream exhibits up to `~1,880 ms` skew while real-time feeds sit at `70–82 ms`.
   - `EpisodeRecorder.emit_event` computes `max_clock_skew_ms` strictly over the 6 real-time market channels (`l2_snapshot`, `l2_delta`, `trade`, `liquidation`, `binance_book_ticker`, `binance_agg_trade`), excluding `ticker`.
   - `audit_qvi_tape.py` enforces `--max-skew-ms` (default `2000`) strictly on those 6 real-time channels, adds `--max-ticker-skew-ms` (default `10000`) for `ticker`, reports `binance_agg_trade` count per episode, and emits a non-fatal `[warn]` when `has_binance_oracle=True` symbols yield `binance_agg_trade == 0`.
4. **Updated `sniper-tokio` Disk Projection (`11 GiB` Free, `3.0 GiB` Hard Floor $\implies$ `8.0 GiB` Usable Budget)**:
   - Pre-patch unfiltered BBO reached `~64 MB/episode` (`~1.5 GB/day` at 24h or `~0.77 GB/day` at 12 ep/day). With 250 ms same-price BBO deduplication (`~8–18 MB/episode` compressed under `gzip -6`):
     - **14 days (`3–8` ep/day, `42–112` episodes):** **`0.34 GB – 2.02 GB`** (`>= 5.98 GB` headroom above `3.0 GiB` floor).
     - **30 days (`3–8` ep/day, `90–240` episodes):** **`0.72 GB – 4.32 GB`** (comfortably within `8.0 GiB` usable cap).
     - **30 days heavy (`12` ep/day, `360` episodes @ `18 MB`):** **`~6.48 GB`** (fits inside `8.0 GiB` usable budget with `--min-free-disk-gib 3.0` guard active).

---

## 8. Addendum — Phase 1.1 Dual-Clock Causality Hardening & Phase 1.2 Forensic Deferral

Phase 1.1 closes strictly under **Path 1 (pure Dual-Clock causality)** with zero modifications to `src/domain/tim_hawkes.rs`, `src/domain/qvi_controller.rs`, `Cargo.toml`, or `scripts/`.

1. **Dual-Clock Causality Fix Implemented**:
   - `src/domain/orderbook_l2.rs` (`269` lines): Added `last_exch_ms: i64` and `L2Book50::last_exch_ms()`, recording the Bybit exchange matching timestamp in `apply_snapshot`, `apply_delta`, and `commit`.
   - `src/application/wire_exec.rs` (`157` lines): Hardened `WireExecQueue::drain_ready` to require `release_ns <= recv_ns && release_ns <= book_exch_ns` before executing against `L2Book50`, eliminating stale-WebSocket "time-machine" fills under delivery skew; added `exec_exch_ns: i64` to `ExecutedWireFill`.
   - `src/application/falsifier_qvi.rs` (`347` lines): Added `book_exch_ns(&L2Book50)`; gated Bybit funding settlement on `ev.venue == Venue::Bybit && ev.exch_ms >= m.t_settle_ms` so cross-venue Binance packets cannot prematurely trigger Bybit settlement; gated post-settlement `S1`/`S2` opens (`post_ok`) on `sym.st.5 >= 1 && sym.bh.0.last_exch_ms() >= t_settle_ms`; clamped EOF flat-close submissions to `last_ns.min(bns)` with fail-closed symbol invalidation if residual inventory cannot flatten.
   - `src/application/sim_types.rs` (`301` lines): Added `exec_exch_ns: i64` to `FillTrace` and `FillTrace::from_exec` for dual-clock fill trace auditability.
   - **Adversarial Verification (`14/14` tests PASS)**: Added `test_ws_skew_no_time_machine_fill` in `tests/qvi_causality_e2e_tests.rs` (`8` tests) alongside `tests/qvi_math_and_ledger_tests.rs` (`6` tests), verifying `exec_ns >= release_ns && exec_exch_ns >= release_ns` on every fill, blocking fills on delayed pre-settlement Bybit L2 packets arriving after `t_settle`, and confirming Binance post-settlement events cannot trigger Bybit settlement or `S1`/`S2` entries.
2. **Forensic Finding on Live Episode `20261204_0800Z` (Explicitly Deferred to Phase 1.2)**:
   - Replaying live capture `20261204_0800Z` (`2,071,829` events, `6` treatments + `2` controls, `GLOBAL_MAX_ABS_DRIFT_E8=0`) exposed why the newly built release binary (`data_local/smoke_real_v11.json`) produced far fewer entries than the stale prior release binary (`data_local/smoke_real_report.json`): on `vip0_rtt50ms`, fills dropped from `14`/`14`/`12` (`S1`/`S2`/`S3`) to `0` (`S1_*`), `2` control-only (`S2_*`), and `6`/`8`/`10` (`S3_10s`/`S3_60s`/`S3_180s`).
   - **Root Cause**: With fixed Hawkes baseline $\mu = \mu_+ + \mu_- = 1.0\text{ s}^{-1}$ and total branching mass $(\alpha_{\text{self},f} + \alpha_{\text{cross},f})/\beta_f + (\alpha_{\text{self},s} + \alpha_{\text{cross},s})/\beta_s = 0.30 + 0.60 = 0.90$ (`src/domain/tim_hawkes.rs`), steady-state endogeneity satisfies $\rho_t = 0.90\lambda / (1.0 + 0.90\lambda)$, saturating at $\rho_t \ge \rho_{\text{crit}} = 0.85$ whenever trade arrival rate reaches $\lambda \ge 6.30\text{ trades/s}$. In turn, `hawkes_allows` at `src/domain/qvi_controller.rs:108-110` blocks all non-reducing entries whenever `input.rho_t >= params.rho_crit_cancel`.
   - **Deferral**: Both `tim_hawkes.rs` and `qvi_controller.rs` remain unchanged in Phase 1.1. Causal online baseline normalization ($\hat{\mu}_t$) combined with scoping the $\rho_{\text{crit}}$ gate is deferred to **Phase 1.2** in a separate session after the Phase 1.1 commit.

---

## 9. Addendum — Phase 1.2 Causal Hawkes Baseline Normalization ($\hat{\mu}_t$) & $\rho_{\text{crit}}$ Gate Scope

Phase 1.2 resolves the stationary-rate $\rho_t$ saturation identified in Section 8 strictly inside `src/domain/tim_hawkes.rs`, `src/domain/qvi_controller.rs`, `tests/`, and `DOCS/` (zero modifications to `scripts/`, `Cargo.toml`, or other `src/` modules).

1. **Causal Exponential Baseline Normalization (`src/domain/tim_hawkes.rs`, `285` lines)**:
   - Added causal slow event-rate counter `n_base: f64` (`BASELINE_TAU_SEC = 120.0` s) decayed in `advance_time` via $n_{\text{base}}(t_n^-) = n_{\text{base}}(t_{n-1}) e^{-\Delta t / 120.0}$ and incremented (`n_base += 1.0`) exclusively on Bybit trade/liquidation arrivals in `on_bybit_trade`.
   - In `recompute_derived`, replaced the fixed $\mu = \mu_+ + \mu_-$ denominator with $\mu_{\text{eff}} = \max(\mu_{\text{floor}}, n_{\text{base}} / 120.0)$ where $\mu_{\text{floor}} = \mu_+ + \mu_-$ and $f_+ = \mu_+ / \mu_{\text{floor}}$:
     $$\lambda_+ = \mu_{\text{eff}} f_+ + R_+, \qquad \lambda_- = \mu_{\text{eff}} (1 - f_+) + R_-, \qquad \rho_t = \operatorname{clamp}\!\left(\frac{R_+ + R_-}{\mu_{\text{eff}} + R_+ + R_-},\, 0,\, 1\right)$$
   - **Dimensional Regimes**:
     - *Low-rate regime* ($< 120$ trades in $120\text{ s}$, e.g. $3$ trades in $1\text{ s}$): $n_{\text{base}} / 120 < 1.0 \implies \mu_{\text{eff}} = \mu_{\text{floor}} = 1.0\text{ s}^{-1}$ exact.
     - *Stationary liquid regime* ($n = 0.90$, $\lambda = 100\text{ trades/s}$ over $360\text{ s}$): $\mu_{\text{eff}} \approx 95.025\text{ s}^{-1}$ and $\rho_{\text{eq}} \approx 0.90 / 1.90 = 0.474$ ($\approx 0.487$ at $360\text{ s}$, $< 0.60$).
     - *Burst regime*: Frozen-baseline asymptotic critical jump is $\ge 6.30\times$; over a finite $\le 2\text{ s}$ horizon, because $2/3$ of branching mass sits in the $20\text{ s}$ slow kernel ($\beta_s = 0.05\text{ s}^{-1}$), a $10\times$ burst elevates $\rho_t \approx 0.773$ ($0.784$ peak at $4.1\text{ s}$) with $d\rho/dt > 0$, while $\ge 21.2\times$ ($25\times$) crosses $\rho_t \ge 0.85$ and $d\rho/dt > 0$ in $\sim 1.18\text{ s} \le 2\text{ s}$.
2. **$\rho_{\text{crit}}$ Gate Scope (`src/domain/qvi_controller.rs`, `183` lines)**:
   - Scoped `hawkes_allows` so inventory-reducing moves always pass, S1 opens (`require_decel_on_open == true`) require $\rho_t < \rho_{\text{crit}} \land d\rho/dt < 0$, and S2/S3 `ImpulsiveTaker` opens (`require_decel_on_open == false`) are not blocked by $\rho_t \ge \rho_{\text{crit}}$, while line `156` keeps `rho_t >= rho_crit_cancel` active to cancel `PassiveQuote` and reject blocked S1 opens (`CancelReason::CriticalHawkesRegime`).
3. **Adversarial QA & Dual-Clock Phase 1.2 Live Replay (`20261204_0800Z`)**:
   - Updated controller gate assertions across `tests/qvi_math_and_ledger_tests.rs` (`1117` lines, `7` tests) and `tests/qvi_causality_e2e_tests.rs` (`2410` lines, `8` tests), adding `test_hawkes_causal_baseline_normalization_stationary_vs_burst` (**`15/15` tests PASS**).
   - Release scan (`.\target\release\vortex-qvi.exe scan-qvi-funding --tapes data_local\smoke_real`) on `20261204_0800Z` (`2,071,829` events, `6` treatments, `2` controls, `0` invalidated, `GLOBAL_MAX_ABS_DRIFT_E8=0`) unlocked S1 (`0` $\to$ `12` fills on `vip0_rtt50ms`), S2 (`2` control-only $\to$ `10–12` fills), and S3 (`6/8/10` $\to$ `12` fills):

| Variant | `vip0_rtt50ms` Mean (bps) | `vip0_rtt50ms` Ctrl (bps) | `vip0_rtt50ms` `fill_count` | `vip0_rtt50ms` Verdict | `diag_zero` Mean (bps) | `diag_zero` Ctrl (bps) | `diag_zero` `fill_count` |
| :--- | :---: | :---: | :---: | :--- | :---: | :---: | :---: |
| `S1_30s` | `-153.547` | `-12.537` | `12` | `InsufficientData` | `-138.821` | `1.547` | `12` |
| `S1_90s` | `-116.270` | `-12.537` | `12` | `InsufficientData` | `-113.188` | `1.547` | `12` |
| `S1_180s` | `-143.765` | `-12.537` | `12` | `InsufficientData` | `-162.040` | `1.547` | `14` |
| `S2_5s` | `48.961` | `-20.069` | `12` | `InsufficientData` | `46.967` | `-6.314` | `12` |
| `S2_15s` | `114.354` | `-13.379` | `10` | `InsufficientData` | `115.737` | `0.315` | `12` |
| `S2_60s` | `7.190` | `-18.130` | `10` | `InsufficientData` | `20.934` | `-4.988` | `12` |
| `S3_10s` | `7.829` | `0.000` | `12` | `InsufficientData` | `80.085` | `0.121` | `16` |
| `S3_60s` | `-9.044` | `0.000` | `12` | `InsufficientData` | `64.540` | `-14.968` | `16` |
| `S3_180s` | `18.389` | `0.000` | `12` | `InsufficientData` | `90.404` | `-12.535` | `16` |

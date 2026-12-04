# VORTEX-QVI Project Constitution

## Constitutional Laws (Inviolable)
1. **Dependencies**: `Cargo.toml` is frozen to EXACTLY 3 dependencies (`serde`, `serde_json`, `thiserror`) with zero `[dev-dependencies]`.
2. **Line Limits**: Every file under `src/**/*.rs` MUST remain <= 350 real lines after `cargo fmt` (`src/interfaces/cli.rs` <= 180 lines). `#[rustfmt::skip]` is forbidden.
3. **Safety**: `#![forbid(unsafe_code)]` in `src/lib.rs` and `src/main.rs`. Zero `.unwrap(`, `.expect(`, `panic!(`, `todo!(`, `unimplemented!(`, or standalone `unsafe` tokens anywhere in `src/`.
4. **Encoding & Build**: 100% UTF-8 without BOM and LF-only (`\n`) line endings in every file. Always build with `$env:CARGO_BUILD_JOBS = "2"`.
5. **Accounting & Causality**: Checked `i128` E8 (`SCALE_E8 = 100_000_000`) accounting with `|drift_e8| == 0` at every fill, funding settlement (`CF_fund = -q * P_mark(T_settle) * fr`), and mandatory EOF flat close. O(1) RAM tape streaming. Zero look-ahead (`t_exec >= t + rtt_ms` against real L2 Top-50 book).

## Disjoint Module Ownership
- **Core / CLI**: `Cargo.toml`, `rustfmt.toml`, `.gitattributes`, `.gitignore`, `AGENTS.md`, `src/lib.rs`, `src/main.rs`, `src/**/mod.rs`, `src/domain/error.rs`, `src/domain/types.rs`, `src/interfaces/cli.rs`, `src/interfaces/cli_qvi.rs`
- **Math & Stats SSOT**: `src/domain/tim_hawkes.rs`, `src/domain/qvi_controller.rs`, `src/domain/normal_dist.rs`, `src/domain/stats.rs`
- **Book, Ledger & Engine**: `src/domain/fees.rs`, `src/domain/ledger.rs`, `src/domain/orderbook_l2.rs`, `src/infrastructure/qvi_tape_reader.rs`, `src/application/sim_types.rs`, `src/application/wire_exec.rs`, `src/application/falsifier_qvi.rs`
- **Recorder & Auditor**: `scripts/record_qvi_funding_l2.py`, `scripts/audit_qvi_tape.py`, `scripts/run_qvi_sweep.ps1`
- **QA & Red-Team**: `tests/qvi_math_and_ledger_tests.rs`, `tests/qvi_causality_e2e_tests.rs`
- **Forensic Docs**: `DOCS/PHASE_0_1_VORTEX_QVI_CLOSURE_REPORT.md`, `DOCS/INDEX.md`

## 6 Blocking Closure Gates
1. `cargo fmt --all -- --check` (EXIT 0)
2. `$env:CARGO_BUILD_JOBS = "2"; cargo clippy --all-targets --all-features -- -D warnings -W unreachable_pub` (EXIT 0)
3. `$env:CARGO_BUILD_JOBS = "2"; cargo test --all-targets -- --nocapture` (100% PASS)
4. `Cargo.toml` 3 deps audit, all `src/**/*.rs` <= 350 lines (`cli.rs` <= 180), `python -m py_compile` on `scripts/*.py`
5. Zero forbidden patterns in `src/`
6. 100% UTF-8 no-BOM + LF-only; CLI E2E `GLOBAL_MAX_ABS_DRIFT_E8 == 0`; `DOCS/` sealed.

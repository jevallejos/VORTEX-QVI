use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use vortex_qvi::application::falsifier_qvi::run_episode;
use vortex_qvi::application::sim_types::{
    DecisionTrace, ExecutionProfileId, FillTrace, ScanReport, SimConfig,
};
use vortex_qvi::domain::qvi_controller::{
    decide_with_hawkes_gate, CancelReason, QviControllerParams, QviDecision, QviMarketInput,
};
use vortex_qvi::domain::types::{Direction, Side, TapeEvent, TapePayload, Venue, SCALE_E8};
use vortex_qvi::infrastructure::qvi_tape_reader::{
    sha256_file_hex, EpisodeManifest, SymbolManifest,
};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let id = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("vortex_qvi_e2e_{prefix}_{pid}_{id}"));
        if path.exists() {
            let _ = fs::remove_dir_all(&path);
        }
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn ev(recv_ns: i64, venue: Venue, symbol: &str, body: TapePayload) -> TapeEvent {
    TapeEvent {
        v: 1,
        recv_ns,
        exch_ms: recv_ns / 1_000_000,
        venue,
        symbol: symbol.to_owned(),
        body,
    }
}

fn sym_meta(
    symbol: &str,
    interval_h: u32,
    fr_e8: i64,
    mark_e8: i64,
    is_control: bool,
    is_anchor_btc: bool,
    has_binance_oracle: bool,
) -> SymbolManifest {
    SymbolManifest {
        symbol: symbol.to_owned(),
        funding_interval_hours: interval_h,
        predicted_fr: fr_e8 as f64 / SCALE_E8 as f64,
        predicted_fr_e8: fr_e8,
        settled_fr: Some(fr_e8 as f64 / SCALE_E8 as f64),
        settled_fr_e8: Some(fr_e8),
        mark_price_settle_e8: Some(mark_e8),
        is_control,
        is_anchor_btc,
        l2_corrupted: false,
        l2_gap_count: 0,
        has_binance_oracle,
    }
}

fn write_episode_dir(
    ep_dir: &Path,
    episode_id: &str,
    cluster_hour_utc: &str,
    t_settle_ms: i64,
    mut events: Vec<TapeEvent>,
    symbols: Vec<SymbolManifest>,
    gzip_tape: bool,
) {
    fs::create_dir_all(ep_dir).expect("create episode dir");
    events.sort_by_key(|e| e.recv_ns);

    let mut jsonl = String::new();
    for item in &events {
        jsonl.push_str(&serde_json::to_string(item).expect("serialize event"));
        jsonl.push('\n');
    }

    let plain_path = ep_dir.join("events.jsonl");
    fs::write(&plain_path, jsonl.as_bytes()).expect("write plain jsonl");

    let (tape_file, final_path) = if gzip_tape {
        let gz_path = ep_dir.join("events.jsonl.gz");
        let py = "import gzip, pathlib, sys; \
            src = pathlib.Path(sys.argv[1]).read_bytes(); \
            dst = pathlib.Path(sys.argv[2]); \
            f = gzip.open(dst, 'wb'); f.write(src); f.close()";
        let out = Command::new("python")
            .args(["-c", py])
            .arg(&plain_path)
            .arg(&gz_path)
            .output()
            .expect("invoke python gzip");
        assert!(
            out.status.success(),
            "python gzip failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        fs::remove_file(&plain_path).expect("remove plain jsonl after gzip");
        ("events.jsonl.gz".to_owned(), gz_path)
    } else {
        ("events.jsonl".to_owned(), plain_path)
    };

    let sha256 = sha256_file_hex(&final_path).expect("sha256");
    let manifest = EpisodeManifest {
        schema_version: 1,
        episode_id: episode_id.to_owned(),
        cluster_hour_utc: cluster_hour_utc.to_owned(),
        t_settle_ms,
        window_start_ms: t_settle_ms - 360_000,
        window_end_ms: t_settle_ms + 600_000,
        tape_file,
        sha256,
        event_count: events.len() as u64,
        max_clock_skew_ms: 0,
        symbols,
    };
    fs::write(
        ep_dir.join("manifest.json"),
        serde_json::to_string_pretty(&manifest).expect("serialize manifest"),
    )
    .expect("write manifest");
}

fn assert_decisions_bit_identical(a: &[DecisionTrace], b: &[DecisionTrace]) {
    assert_eq!(a.len(), b.len(), "decision trace length mismatch");
    for (da, db) in a.iter().zip(b.iter()) {
        assert_eq!(da.symbol, db.symbol);
        assert_eq!(da.profile_id, db.profile_id);
        assert_eq!(da.variant_id, db.variant_id);
        assert_eq!(da.ts_ns, db.ts_ns);
        assert_eq!(da.action, db.action);
        assert_eq!(da.edge_bps.to_bits(), db.edge_bps.to_bits());
        assert_eq!(
            da.net_advantage_bps.to_bits(),
            db.net_advantage_bps.to_bits()
        );
        assert_eq!(
            serde_json::to_vec(da).expect("json da"),
            serde_json::to_vec(db).expect("json db")
        );
    }
}

fn assert_fills_bit_identical(a: &[FillTrace], b: &[FillTrace]) {
    assert_eq!(a.len(), b.len(), "fill trace length mismatch");
    for (fa, fb) in a.iter().zip(b.iter()) {
        assert_eq!(fa, fb);
        assert_eq!(
            serde_json::to_vec(fa).expect("json fa"),
            serde_json::to_vec(fb).expect("json fb")
        );
    }
}

#[test]
fn test_zero_look_ahead_bit_for_bit() {
    let tmp = TempDirGuard::new("zero_look_ahead");
    let t_settle_ms: i64 = 1_796_083_200_000;
    let t0_ns = t_settle_ms * 1_000_000;
    let t_k = t0_ns + 15_000_000_000; // cutoff t_settle + 15s
    let sym = "ZLOOKUSDT";
    let p100 = 100 * SCALE_E8 as i64;
    let bid99_98 = 9_998_000_000_i64;
    let qty_deep = 1_000 * SCALE_E8 as i64;

    let prefix_events = vec![
        ev(
            t0_ns - 200_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::Ticker {
                mark_price_e8: Some(p100),
                index_price_e8: Some(p100),
                funding_rate_e8: Some(-2_000_000), // -200 bps triggers S3 before T_settle
                next_funding_time_ms: Some(t_settle_ms),
                open_interest_e8: Some(10_000 * SCALE_E8 as i64),
            },
        ),
        ev(
            t0_ns - 190_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Snapshot {
                seq: 1,
                u: 1,
                bids: vec![[bid99_98, qty_deep]],
                asks: vec![[p100, qty_deep]],
            },
        ),
        ev(
            t0_ns - 50_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 2,
                u: 2,
                bids: vec![[bid99_98, qty_deep + 10]],
                asks: vec![],
            },
        ),
        ev(
            t0_ns - 30_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 3,
                u: 3,
                bids: vec![[bid99_98, qty_deep + 20]],
                asks: vec![],
            },
        ),
        ev(
            t0_ns - 5_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 4,
                u: 4,
                bids: vec![[bid99_98, qty_deep + 30]],
                asks: vec![],
            },
        ),
        ev(
            t0_ns - 2_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 5,
                u: 5,
                bids: vec![[bid99_98, qty_deep + 40]],
                asks: vec![],
            },
        ),
        ev(
            t0_ns + 100_000_000,
            Venue::Bybit,
            sym,
            TapePayload::Ticker {
                mark_price_e8: Some(p100),
                index_price_e8: Some(p100),
                funding_rate_e8: Some(-200_000),
                next_funding_time_ms: Some(t_settle_ms),
                open_interest_e8: Some(10_000 * SCALE_E8 as i64),
            },
        ),
        ev(
            t0_ns + 1_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::Trade {
                price_e8: p100,
                qty_e8: 10_000 * SCALE_E8 as i64, // $1,000,000 Bybit sell -> negative i_trans (S2 Short) & positive -e_mech (S1 Long)
                side: Side::Sell,
                trade_id: "t-post-1".to_owned(),
            },
        ),
        ev(
            t0_ns + 1_200_000_000,
            Venue::Binance,
            sym,
            TapePayload::BinanceAggTrade {
                price_e8: p100,
                qty_e8: 1_000 * SCALE_E8 as i64, // $100,000 Binance buy -> negative -beta_lead*i_perm_lead reinforces -e_mech > 0
                side: Side::Buy,
                agg_id: 9001,
            },
        ),
        ev(
            t0_ns + 2_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 6,
                u: 6,
                bids: vec![[bid99_98, qty_deep + 50]],
                asks: vec![],
            },
        ),
        ev(
            t0_ns + 3_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 7,
                u: 7,
                bids: vec![[bid99_98, qty_deep + 60]],
                asks: vec![],
            },
        ),
        ev(
            t0_ns + 6_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 8,
                u: 8,
                bids: vec![[bid99_98, qty_deep + 70]],
                asks: vec![],
            },
        ),
        ev(
            t0_ns + 7_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 9,
                u: 9,
                bids: vec![[bid99_98, qty_deep + 80]],
                asks: vec![],
            },
        ),
    ];

    let mut tape_a = prefix_events.clone();
    tape_a.extend([
        ev(
            t0_ns + 20_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::Trade {
                price_e8: p100,
                qty_e8: 500 * SCALE_E8 as i64,
                side: Side::Sell,
                trade_id: "t-calm-20".to_owned(),
            },
        ),
        ev(
            t0_ns + 40_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 10,
                u: 10,
                bids: vec![[bid99_98, qty_deep + 90]],
                asks: vec![],
            },
        ),
        ev(
            t0_ns + 100_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 11,
                u: 11,
                bids: vec![[bid99_98, qty_deep + 100]],
                asks: vec![],
            },
        ),
        ev(
            t0_ns + 200_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 12,
                u: 12,
                bids: vec![[bid99_98, qty_deep + 110]],
                asks: vec![],
            },
        ),
    ]);

    let shock_bid = 950 * SCALE_E8 as i64;
    let shock_ask = 1_050 * SCALE_E8 as i64;
    let mut tape_b = prefix_events;
    tape_b.extend([
        ev(
            t0_ns + 20_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::Trade {
                price_e8: shock_ask,
                qty_e8: 50_000 * SCALE_E8 as i64,
                side: Side::Sell,
                trade_id: "t-shock-20".to_owned(),
            },
        ),
        ev(
            t0_ns + 20_100_000_000,
            Venue::Binance,
            sym,
            TapePayload::BinanceAggTrade {
                price_e8: shock_ask,
                qty_e8: 80_000 * SCALE_E8 as i64,
                side: Side::Buy,
                agg_id: 9999,
            },
        ),
        ev(
            t0_ns + 20_200_000_000,
            Venue::Bybit,
            sym,
            TapePayload::Ticker {
                mark_price_e8: Some(1_000 * SCALE_E8 as i64),
                index_price_e8: Some(1_000 * SCALE_E8 as i64),
                funding_rate_e8: Some(9_000_000),
                next_funding_time_ms: Some(t_settle_ms + 3_600_000),
                open_interest_e8: Some(50_000 * SCALE_E8 as i64),
            },
        ),
        ev(
            t0_ns + 40_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 10,
                u: 10,
                bids: vec![[bid99_98, 0], [shock_bid, qty_deep]],
                asks: vec![[p100, 0], [shock_ask, qty_deep]],
            },
        ),
        ev(
            t0_ns + 100_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 11,
                u: 11,
                bids: vec![[shock_bid - 10 * SCALE_E8 as i64, qty_deep]],
                asks: vec![[shock_ask + 10 * SCALE_E8 as i64, qty_deep]],
            },
        ),
        ev(
            t0_ns + 200_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 12,
                u: 12,
                bids: vec![[shock_bid - 20 * SCALE_E8 as i64, qty_deep]],
                asks: vec![[shock_ask + 20 * SCALE_E8 as i64, qty_deep]],
            },
        ),
    ]);

    let meta = vec![sym_meta(sym, 1, -200_000, p100, false, false, true)];
    let dir_a = tmp.path.join("ep_a");
    let dir_b = tmp.path.join("ep_b");
    write_episode_dir(
        &dir_a,
        "ep_a",
        "2026-12-01T00:00:00Z",
        t_settle_ms,
        tape_a,
        meta.clone(),
        false,
    );
    write_episode_dir(
        &dir_b,
        "ep_b",
        "2026-12-01T00:00:00Z",
        t_settle_ms,
        tape_b,
        meta,
        false,
    );

    let cfg = SimConfig::default();
    let (rep_a, decs_a, fills_a) = run_episode(&dir_a, &cfg, true).expect("run tape A");
    let (rep_b, decs_b, fills_b) = run_episode(&dir_b, &cfg, true).expect("run tape B");
    assert_eq!(rep_a.max_abs_drift_e8, 0);
    assert_eq!(rep_b.max_abs_drift_e8, 0);

    let decs_a_pre: Vec<DecisionTrace> =
        decs_a.iter().filter(|d| d.ts_ns <= t_k).cloned().collect();
    let decs_b_pre: Vec<DecisionTrace> =
        decs_b.iter().filter(|d| d.ts_ns <= t_k).cloned().collect();
    let fills_a_pre: Vec<FillTrace> = fills_a
        .iter()
        .filter(|f| f.exec_ns <= t_k)
        .cloned()
        .collect();
    let fills_b_pre: Vec<FillTrace> = fills_b
        .iter()
        .filter(|f| f.exec_ns <= t_k)
        .cloned()
        .collect();

    assert!(
        decs_a_pre.iter().any(|d| d.variant_id.starts_with("S3_")),
        "expected S3 decision before cutoff"
    );
    assert!(
        decs_a_pre.iter().any(|d| d.variant_id.starts_with("S1_")),
        "expected S1 decision before cutoff"
    );
    assert!(
        decs_a_pre.iter().any(|d| d.variant_id.starts_with("S2_")),
        "expected S2 decision before cutoff"
    );
    assert!(!fills_a_pre.is_empty(), "expected fills before cutoff");
    for f in fills_a_pre.iter().filter(|f| f.reason == "entry") {
        let expected_side = if f.variant_id.starts_with("S2_") {
            Side::Sell // +sgn(fr) with fr < 0
        } else {
            Side::Buy // -sgn(fr) with fr < 0 for S1 and S3
        };
        assert_eq!(
            f.fill.side, expected_side,
            "wrong grid direction for {}",
            f.variant_id
        );
    }

    assert_decisions_bit_identical(&decs_a_pre, &decs_b_pre);
    assert_fills_bit_identical(&fills_a_pre, &fills_b_pre);

    // Post-cutoff traces must diverge due to future shock, confirming the shock was nontrivial.
    let fills_a_post: Vec<&FillTrace> = fills_a.iter().filter(|f| f.exec_ns > t_k).collect();
    let fills_b_post: Vec<&FillTrace> = fills_b.iter().filter(|f| f.exec_ns > t_k).collect();
    assert_ne!(fills_a_post, fills_b_post);
}

#[test]
fn test_causal_wire_latency_50ms_and_250ms() {
    let tmp = TempDirGuard::new("wire_latency");
    let t_settle_ms: i64 = 1_796_086_800_000;
    let ts0 = t_settle_ms * 1_000_000;
    let t_0 = ts0 - 5_000_000_000; // inside S3 window before T_settle
    let sym = "LATUSDT";

    let p99_98 = 9_998_000_000_i64;
    let p100 = 100 * SCALE_E8 as i64;
    let p100_98 = 10_098_000_000_i64;
    let p101 = 101 * SCALE_E8 as i64;
    let p101_98 = 10_198_000_000_i64;
    let p102 = 102 * SCALE_E8 as i64;
    let qty = 1_000 * SCALE_E8 as i64;

    let events = vec![
        ev(
            ts0 - 100_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::Ticker {
                mark_price_e8: Some(p100),
                index_price_e8: Some(p100),
                funding_rate_e8: Some(0),
                next_funding_time_ms: Some(t_settle_ms),
                open_interest_e8: Some(qty),
            },
        ),
        ev(
            ts0 - 90_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Snapshot {
                seq: 1,
                u: 1,
                bids: vec![[p99_98, qty]],
                asks: vec![[p100, qty]],
            },
        ),
        ev(
            t_0 - 1_000_000,
            Venue::Bybit,
            sym,
            TapePayload::Ticker {
                mark_price_e8: Some(p100),
                index_price_e8: Some(p100),
                funding_rate_e8: Some(-5_000_000), // -500 bps => strong Buy on S3
                next_funding_time_ms: Some(t_settle_ms),
                open_interest_e8: Some(qty),
            },
        ),
        ev(
            t_0,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 2,
                u: 2,
                bids: vec![[p99_98, qty + 1]],
                asks: vec![],
            },
        ),
        ev(
            t_0 + 10_000_000, // +10ms: ask still $100.00
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 3,
                u: 3,
                bids: vec![[p99_98, qty + 2]],
                asks: vec![],
            },
        ),
        ev(
            t_0 + 20_000_000, // +20ms: ask moves to $101.00
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 4,
                u: 4,
                bids: vec![[p99_98, 0], [p100_98, qty]],
                asks: vec![[p100, 0], [p101, qty]],
            },
        ),
        ev(
            t_0 + 60_000_000, // +60ms: ask still $101.00
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 5,
                u: 5,
                bids: vec![[p100_98, qty + 1]],
                asks: vec![],
            },
        ),
        ev(
            t_0 + 100_000_000, // +100ms: ask moves to $102.00
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 6,
                u: 6,
                bids: vec![[p100_98, 0], [p101_98, qty]],
                asks: vec![[p101, 0], [p102, qty]],
            },
        ),
        ev(
            t_0 + 260_000_000, // +260ms: ask still $102.00
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 7,
                u: 7,
                bids: vec![[p101_98, qty + 1]],
                asks: vec![],
            },
        ),
        ev(
            ts0,
            Venue::Bybit,
            sym,
            TapePayload::Ticker {
                mark_price_e8: Some(p102),
                index_price_e8: Some(p102),
                funding_rate_e8: Some(-200_000),
                next_funding_time_ms: Some(t_settle_ms),
                open_interest_e8: Some(qty),
            },
        ),
        ev(
            ts0 + 1_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 8,
                u: 8,
                bids: vec![[p101_98, qty + 2]],
                asks: vec![],
            },
        ),
        ev(
            ts0 + 2_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 9,
                u: 9,
                bids: vec![[p101_98, qty + 3]],
                asks: vec![],
            },
        ),
    ];

    let ep_dir = tmp.path.join("ep_lat");
    write_episode_dir(
        &ep_dir,
        "ep_lat",
        "2026-12-01T01:00:00Z",
        t_settle_ms,
        events,
        vec![sym_meta(sym, 1, -200_000, p102, false, false, false)],
        false,
    );

    let (rep, _decs, fills) = run_episode(&ep_dir, &SimConfig::default(), true).expect("run ep");
    assert_eq!(rep.max_abs_drift_e8, 0);
    assert!(!fills.is_empty());

    let profile_rtt = |pid: ExecutionProfileId| -> i64 {
        match pid {
            ExecutionProfileId::DiagZero => 0,
            ExecutionProfileId::Vip0Rtt5ms => 5,
            ExecutionProfileId::Vip0Rtt50ms => 50,
            ExecutionProfileId::Vip0Rtt250ms => 250,
        }
    };

    for ft in &fills {
        assert!(
            ft.exec_ns >= ft.release_ns,
            "causal violation on {:?}: exec_ns={} < release_ns={}",
            ft.profile_id,
            ft.exec_ns,
            ft.release_ns
        );
        assert!(
            ft.exec_exch_ns >= ft.release_ns,
            "dual-clock violation on {:?}: exec_exch_ns={} < release_ns={}",
            ft.profile_id,
            ft.exec_exch_ns,
            ft.release_ns
        );
        let expected_rtt = profile_rtt(ft.profile_id);
        assert_eq!(
            ft.release_ns,
            ft.submit_ns + expected_rtt * 1_000_000,
            "release_ns mismatch on {:?}",
            ft.profile_id
        );
    }

    let find_entry = |pid: ExecutionProfileId| -> &FillTrace {
        fills
            .iter()
            .find(|f| f.profile_id == pid && f.variant_id == "S3_60s" && f.reason == "entry")
            .expect("entry fill present")
    };

    let f_zero = find_entry(ExecutionProfileId::DiagZero);
    assert_eq!(f_zero.exec_ns, t_0);
    assert_eq!(f_zero.fill.price_e8.0, i128::from(p100));

    let f_5 = find_entry(ExecutionProfileId::Vip0Rtt5ms);
    assert!(f_5.exec_ns >= t_0 + 5_000_000);
    assert_eq!(f_5.fill.price_e8.0, i128::from(p100));

    let f_50 = find_entry(ExecutionProfileId::Vip0Rtt50ms);
    assert!(f_50.exec_ns >= t_0 + 50_000_000);
    assert_ne!(f_50.fill.price_e8.0, i128::from(p100));
    assert_eq!(f_50.fill.price_e8.0, i128::from(p101));

    let f_250 = find_entry(ExecutionProfileId::Vip0Rtt250ms);
    assert!(f_250.exec_ns >= t_0 + 250_000_000);
    assert_eq!(f_250.fill.price_e8.0, i128::from(p102));
}

#[test]
fn test_l2_gap_in_critical_window_fail_closed() {
    let tmp = TempDirGuard::new("l2_gap_crit");
    let t_settle_ms: i64 = 1_796_090_400_000;
    let ts0 = t_settle_ms * 1_000_000;
    let p99_98 = 9_998_000_000_i64;
    let p100 = 100 * SCALE_E8 as i64;
    let qty = 1_000 * SCALE_E8 as i64;

    let mut events = Vec::new();
    for (idx, sym) in ["SYMGOOD", "SYMGAP", "CTRLUSDT"].iter().enumerate() {
        let off = (idx as i64) * 100_000;
        let fr = if *sym == "CTRLUSDT" { 5_000 } else { -200_000 };
        events.push(ev(
            ts0 - 60_000_000_000 + off,
            Venue::Bybit,
            sym,
            TapePayload::Ticker {
                mark_price_e8: Some(p100),
                index_price_e8: Some(p100),
                funding_rate_e8: Some(fr),
                next_funding_time_ms: Some(t_settle_ms),
                open_interest_e8: Some(qty),
            },
        ));
        events.push(ev(
            ts0 - 59_000_000_000 + off,
            Venue::Bybit,
            sym,
            TapePayload::L2Snapshot {
                seq: 1,
                u: 100,
                bids: vec![[p99_98, qty]],
                asks: vec![[p100, qty]],
            },
        ));
        events.push(ev(
            ts0 - 10_000_000_000 + off,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 2,
                u: 101,
                bids: vec![[p99_98, qty + 1]],
                asks: vec![],
            },
        ));
        // Inside critical window [T_settle - 30s, T_settle + 180s]: SYMGAP jumps u: 101 -> 105!
        let gap_u = if *sym == "SYMGAP" { 105 } else { 102 };
        events.push(ev(
            ts0 + 5_000_000_000 + off,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 3,
                u: gap_u,
                bids: vec![[p99_98, qty + 2]],
                asks: vec![],
            },
        ));
        events.push(ev(
            ts0 + 200_000_000_000 + off,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 4,
                u: gap_u + 1,
                bids: vec![[p99_98, qty + 3]],
                asks: vec![],
            },
        ));
    }

    let ep_dir = tmp.path.join("ep_gap");
    write_episode_dir(
        &ep_dir,
        "ep_gap",
        "2026-12-01T02:00:00Z",
        t_settle_ms,
        events,
        vec![
            sym_meta("SYMGOOD", 1, -200_000, p100, false, false, false),
            sym_meta("SYMGAP", 1, -200_000, p100, false, false, false),
            sym_meta("CTRLUSDT", 8, 5_000, p100, true, false, false),
        ],
        false,
    );

    let (rep, _decs, _fills) = run_episode(&ep_dir, &SimConfig::default(), false).expect("run ep");
    assert!(rep.invalidated_symbols >= 1);
    assert_eq!(rep.valid_treatment_symbols, 1);
    assert_eq!(rep.valid_control_symbols, 1);
    assert_eq!(rep.max_abs_drift_e8, 0);
}

fn build_full_7kind_events(t_settle_ms: i64) -> Vec<TapeEvent> {
    let ts0 = t_settle_ms * 1_000_000;
    let p99_98 = 9_998_000_000_i64;
    let p100 = 100 * SCALE_E8 as i64;
    let qty = 1_000 * SCALE_E8 as i64;
    let mut events = Vec::new();

    for (idx, (sym, fr)) in [
        ("TREATUSDT", -200_000_i64),
        ("BTCUSDT", 5_000_i64),
        ("CTRL1USDT", 5_000_i64),
        ("CTRL2USDT", -3_000_i64),
    ]
    .iter()
    .enumerate()
    {
        let off = (idx as i64) * 1_000_000;
        let px = if *sym == "BTCUSDT" {
            60_000 * SCALE_E8 as i64
        } else {
            p100
        };
        let bid = if *sym == "BTCUSDT" {
            59_999 * SCALE_E8 as i64
        } else {
            p99_98
        };
        events.push(ev(
            ts0 - 195_000_000_000 + off,
            Venue::Bybit,
            sym,
            TapePayload::Ticker {
                mark_price_e8: Some(px),
                index_price_e8: Some(px),
                funding_rate_e8: Some(*fr),
                next_funding_time_ms: Some(t_settle_ms),
                open_interest_e8: Some(qty),
            },
        ));
        events.push(ev(
            ts0 - 190_000_000_000 + off,
            Venue::Bybit,
            sym,
            TapePayload::L2Snapshot {
                seq: 1,
                u: 1,
                bids: vec![[bid, qty]],
                asks: vec![[px, qty]],
            },
        ));
        for (k, dt_s) in [
            (2_u64, -175_i64),
            (3, -55),
            (4, -8),
            (5, -5),
            (6, -2),
            (7, 5),
            (8, 10),
        ] {
            events.push(ev(
                ts0 + dt_s * 1_000_000_000 + off,
                Venue::Bybit,
                sym,
                TapePayload::L2Delta {
                    seq: k,
                    u: k,
                    bids: vec![[bid, qty + (k as i64) * 10]],
                    asks: vec![],
                },
            ));
        }
    }

    // Cover remaining TapePayload kinds on TREATUSDT cleanly between L2 ticks
    events.push(ev(
        ts0 + 1_000_000_000,
        Venue::Bybit,
        "TREATUSDT",
        TapePayload::Trade {
            price_e8: p100,
            qty_e8: 5_000 * SCALE_E8 as i64,
            side: Side::Buy,
            trade_id: "tr-e2e-1".to_owned(),
        },
    ));
    events.push(ev(
        ts0 + 1_500_000_000,
        Venue::Bybit,
        "TREATUSDT",
        TapePayload::Liquidation {
            price_e8: p100,
            qty_e8: 200 * SCALE_E8 as i64,
            side: Side::Sell,
        },
    ));
    events.push(ev(
        ts0 + 2_000_000_000,
        Venue::Binance,
        "TREATUSDT",
        TapePayload::BinanceBookTicker {
            bid_price_e8: p99_98,
            bid_qty_e8: 100 * SCALE_E8 as i64,
            ask_price_e8: p100,
            ask_qty_e8: 100 * SCALE_E8 as i64,
            update_id: 777,
        },
    ));
    events.push(ev(
        ts0 + 2_500_000_000,
        Venue::Binance,
        "TREATUSDT",
        TapePayload::BinanceAggTrade {
            price_e8: p100,
            qty_e8: 1_000 * SCALE_E8 as i64,
            side: Side::Buy,
            agg_id: 888,
        },
    ));

    events
}

#[test]
fn test_python_rust_jsonl_parity_and_cli_e2e() {
    let tmp = TempDirGuard::new("parity_cli_e2e");
    let tapes_dir = tmp.path.join("tapes");
    fs::create_dir_all(&tapes_dir).expect("tapes dir");

    let build_syms = |btc_px: i64, alt_px: i64| {
        vec![
            sym_meta("TREATUSDT", 1, -200_000, alt_px, false, false, true),
            sym_meta("BTCUSDT", 8, 5_000, btc_px, false, true, true),
            sym_meta("CTRL1USDT", 8, 5_000, alt_px, true, false, false),
            sym_meta("CTRL2USDT", 8, -3_000, alt_px, true, false, false),
        ]
    };

    let t1_ms: i64 = 1_796_083_200_000;
    let t2_ms: i64 = 1_796_086_800_000;
    let btc_px = 60_000 * SCALE_E8 as i64;
    let alt_px = 100 * SCALE_E8 as i64;

    write_episode_dir(
        &tapes_dir.join("20261201_0000Z"),
        "20261201_0000Z",
        "2026-12-01T00:00:00Z",
        t1_ms,
        build_full_7kind_events(t1_ms),
        build_syms(btc_px, alt_px),
        false,
    );
    write_episode_dir(
        &tapes_dir.join("20261201_0100Z"),
        "20261201_0100Z",
        "2026-12-01T01:00:00Z",
        t2_ms,
        build_full_7kind_events(t2_ms),
        build_syms(btc_px, alt_px),
        true,
    );

    // 1. Audit both episodes with Python auditor
    let audit_script = repo_root().join("scripts").join("audit_qvi_tape.py");
    let audit_out = Command::new("python")
        .arg(&audit_script)
        .arg(&tapes_dir)
        .output()
        .expect("run audit_qvi_tape.py");
    let audit_stdout = String::from_utf8_lossy(&audit_out.stdout);
    let audit_stderr = String::from_utf8_lossy(&audit_out.stderr);
    assert!(
        audit_out.status.success(),
        "audit_qvi_tape.py failed:\nstdout:\n{audit_stdout}\nstderr:\n{audit_stderr}"
    );
    assert!(audit_stdout.contains("[PASS] 20261201_0000Z"));
    assert!(audit_stdout.contains("[PASS] 20261201_0100Z"));

    // 2. Run compiled Rust CLI binary
    let bin_path = env!("CARGO_BIN_EXE_vortex-qvi");

    let info_out = Command::new(bin_path)
        .arg("chassis-info")
        .output()
        .expect("run chassis-info");
    assert!(info_out.status.success());
    let info_stdout = String::from_utf8_lossy(&info_out.stdout);
    assert!(info_stdout.contains("ENGINE=VORTEX-QVI"));
    assert!(info_stdout.contains("SCALE_E8=100000000"));
    assert!(info_stdout.contains("M_CUM=311"));

    let info_json_out = Command::new(bin_path)
        .args(["chassis-info", "--json"])
        .output()
        .expect("run chassis-info --json");
    assert!(info_json_out.status.success());
    let info_val: serde_json::Value =
        serde_json::from_slice(&info_json_out.stdout).expect("parse chassis-info --json");
    assert_eq!(info_val["engine"], "VORTEX-QVI");
    assert_eq!(info_val["m_cum"], 311);

    let scan_out = Command::new(bin_path)
        .args(["scan-qvi-funding", "--tapes"])
        .arg(&tapes_dir)
        .output()
        .expect("run scan-qvi-funding");
    let scan_stdout = String::from_utf8_lossy(&scan_out.stdout);
    let scan_stderr = String::from_utf8_lossy(&scan_out.stderr);
    assert!(
        scan_out.status.success(),
        "scan-qvi-funding failed:\nstdout:\n{scan_stdout}\nstderr:\n{scan_stderr}"
    );
    assert!(scan_stdout.contains("GLOBAL_MAX_ABS_DRIFT_E8=0"));
    assert!(scan_stdout.contains("EPISODES_SCANNED=2"));

    let scan_json_out = Command::new(bin_path)
        .args(["scan-qvi-funding", "--tapes"])
        .arg(&tapes_dir)
        .arg("--json")
        .output()
        .expect("run scan-qvi-funding --json");
    assert!(scan_json_out.status.success());
    let report: ScanReport =
        serde_json::from_slice(&scan_json_out.stdout).expect("deserialize ScanReport");
    assert_eq!(report.episode_count, 2);
    assert_eq!(report.valid_treatment_clusters, 2);
    assert_eq!(report.valid_control_clusters, 2);
    assert_eq!(report.global_max_abs_drift_e8, 0);
    assert_eq!(report.episodes.len(), 2);
    assert_eq!(report.profiles.len(), 4);

    // P0-3 invariant: with unambiguous pre-settle L2 ticks (> 1s before T_settle),
    // diag_zero - vip0_rtt50ms == +11.000 bps (round-trip VIP-0 taker fees 2 * 5.5 bps)
    let p_bind = report
        .profiles
        .iter()
        .find(|p| p.profile_id == ExecutionProfileId::Vip0Rtt50ms)
        .expect("vip0_rtt50ms profile");
    let p_diag = report
        .profiles
        .iter()
        .find(|p| p.profile_id == ExecutionProfileId::DiagZero)
        .expect("diag_zero profile");
    for s3_id in ["S3_10s", "S3_60s", "S3_180s"] {
        let v_bind = p_bind
            .variants
            .iter()
            .find(|v| v.variant_id == s3_id)
            .expect("binding S3 variant");
        let v_diag = p_diag
            .variants
            .iter()
            .find(|v| v.variant_id == s3_id)
            .expect("diag S3 variant");
        let fee_gap = v_diag.mean_bps - v_bind.mean_bps;
        assert!(
            (fee_gap - 11.0).abs() <= 0.02,
            "{s3_id} fee gap mismatch: diag={} bind={} diff={fee_gap}",
            v_diag.mean_bps,
            v_bind.mean_bps
        );
    }
}

#[test]
fn test_python_recorder_offline_smoke() {
    let root = repo_root();
    let rec_py = root.join("scripts").join("record_qvi_funding_l2.py");
    let aud_py = root.join("scripts").join("audit_qvi_tape.py");

    // 1. py_compile both Python scripts
    let pyc = Command::new("python")
        .args(["-m", "py_compile"])
        .arg(&rec_py)
        .arg(&aud_py)
        .output()
        .expect("run py_compile");
    assert!(
        pyc.status.success(),
        "py_compile failed: {}",
        String::from_utf8_lossy(&pyc.stderr)
    );

    // 2. Direct Python unit tests via importlib (no network)
    let py_unit = r#"
import importlib.util
import sys

spec = importlib.util.spec_from_file_location("record_qvi_funding_l2", sys.argv[1])
assert spec is not None and spec.loader is not None
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

# (a) decimal_str_to_e8
assert mod.decimal_str_to_e8("0.0012") == 120_000
assert mod.decimal_str_to_e8("-0.00255") == -255_000
assert mod.decimal_str_to_e8("0.00000001") == 1
assert mod.decimal_str_to_e8("-0.00000001") == -1
assert mod.decimal_str_to_e8("0.000000005") == 1
assert mod.decimal_str_to_e8("98765.43210987") == 9_876_543_210_987

# (b) select_episode_symbols across mixed 1h/2h/4h/8h + nextFundingTime + 12bps + BTC anchor + max 2 controls
next_hr = 1_796_083_200_000
instruments = [
    {"symbol": "TREAT1HUSDT", "contractType": "LinearPerpetual", "status": "Trading", "fundingInterval": "60"},
    {"symbol": "TREAT2HUSDT", "contractType": "LinearPerpetual", "status": "Trading", "fundingInterval": "120"},
    {"symbol": "SKIP4HUSDT", "contractType": "LinearPerpetual", "status": "Trading", "fundingInterval": "240"},
    {"symbol": "MID8HUSDT", "contractType": "LinearPerpetual", "status": "Trading", "fundingInterval": "480"},
    {"symbol": "BTCUSDT", "contractType": "LinearPerpetual", "status": "Trading", "fundingInterval": "480"},
    {"symbol": "CTRLAUSDT", "contractType": "LinearPerpetual", "status": "Trading", "fundingInterval": "480"},
    {"symbol": "CTRLBUSDT", "contractType": "LinearPerpetual", "status": "Trading", "fundingInterval": "240"},
    {"symbol": "CTRLCUSDT", "contractType": "LinearPerpetual", "status": "Trading", "fundingInterval": "480"},
]
tickers = [
    {"symbol": "TREAT1HUSDT", "fundingRate": "-0.0018", "nextFundingTime": str(next_hr), "markPrice": "12.5", "turnover24h": "1000000"},
    {"symbol": "TREAT2HUSDT", "fundingRate": "0.0012", "nextFundingTime": str(next_hr), "markPrice": "3.4", "turnover24h": "2000000"},
    {"symbol": "SKIP4HUSDT", "fundingRate": "-0.0050", "nextFundingTime": str(next_hr + 3_600_000), "markPrice": "5.0", "turnover24h": "9000000"},
    {"symbol": "MID8HUSDT", "fundingRate": "0.0005", "nextFundingTime": str(next_hr), "markPrice": "2.0", "turnover24h": "9000000"},
    {"symbol": "BTCUSDT", "fundingRate": "0.0001", "nextFundingTime": str(next_hr + 7_200_000), "markPrice": "65000.0", "turnover24h": "900000000"},
    {"symbol": "CTRLAUSDT", "fundingRate": "0.0001", "nextFundingTime": str(next_hr), "markPrice": "100.0", "turnover24h": "50000000"},
    {"symbol": "CTRLBUSDT", "fundingRate": "-0.00005", "nextFundingTime": str(next_hr), "markPrice": "50.0", "turnover24h": "80000000"},
    {"symbol": "CTRLCUSDT", "fundingRate": "0.0", "nextFundingTime": str(next_hr), "markPrice": "10.0", "turnover24h": "1000000"},
]
sel = mod.select_episode_symbols(tickers, instruments, next_hr)
by_sym = {s["symbol"]: s for s in sel}
assert "TREAT1HUSDT" in by_sym and by_sym["TREAT1HUSDT"]["funding_interval_hours"] == 1 and not by_sym["TREAT1HUSDT"]["is_control"]
assert "TREAT2HUSDT" in by_sym and by_sym["TREAT2HUSDT"]["funding_interval_hours"] == 2 and not by_sym["TREAT2HUSDT"]["is_control"]
assert "SKIP4HUSDT" not in by_sym
assert "MID8HUSDT" not in by_sym
assert "BTCUSDT" in by_sym and by_sym["BTCUSDT"]["is_anchor_btc"] and not by_sym["BTCUSDT"]["is_control"]
ctrls = [s["symbol"] for s in sel if s["is_control"]]
assert ctrls == ["CTRLBUSDT", "CTRLAUSDT"], f"unexpected controls: {ctrls}"

# (c) RFC 6455 encode_ws_frame / decode_ws_frame round-trips + ping/pong + partial framing
for size in (10, 500, 70_000):
    payload = bytes((i % 251) for i in range(size))
    for masked in (False, True):
        wire = mod.encode_ws_frame(0x1, payload, masked=masked)
        # Partial buffer checks at multiple cut points
        for cut in (0, 1, 2, len(wire) // 2, len(wire) - 1):
            partial_res, rem = mod.decode_ws_frame(wire[:cut])
            assert partial_res is None and rem == wire[:cut]
        decoded, tail = mod.decode_ws_frame(wire)
        assert decoded == (True, 0x1, payload) and tail == b""

ping_wire = mod.encode_ws_frame(0x9, b"hb", masked=True)
pong_wire = mod.encode_ws_frame(0xA, b"hb", masked=False)
combined = ping_wire + pong_wire
f1, rest = mod.decode_ws_frame(combined)
f2, rest2 = mod.decode_ws_frame(rest)
assert f1 == (True, 0x9, b"hb")
assert f2 == (True, 0xA, b"hb")
assert rest2 == b""

# (d) P1-1: max-treatments cap sorted by (-|fr|, -turnover24h, sym) + disk guard
ten_inst = [
    {"symbol": f"TRT{i}USDT", "contractType": "LinearPerpetual", "status": "Trading", "fundingInterval": "60"}
    for i in range(10)
] + [
    {"symbol": "BTCUSDT", "contractType": "LinearPerpetual", "status": "Trading", "fundingInterval": "480"}
]
ten_tks = [
    {
        "symbol": f"TRT{i}USDT",
        "fundingRate": f"{0.0012 + 0.0001 * (i // 2):.4f}",
        "nextFundingTime": str(next_hr),
        "markPrice": "10.0",
        "turnover24h": str((10 - i) * 1_000_000),
    }
    for i in range(10)
] + [
    {"symbol": "BTCUSDT", "fundingRate": "0.0001", "nextFundingTime": str(next_hr), "markPrice": "65000.0", "turnover24h": "900000000"}
]
capped = mod.select_episode_symbols(ten_tks, ten_inst, next_hr)
capped_treats = [s["symbol"] for s in capped if not s["is_control"] and not s["is_anchor_btc"]]
assert len(capped_treats) == 6
assert capped_treats[:4] == ["TRT8USDT", "TRT9USDT", "TRT6USDT", "TRT7USDT"], capped_treats

# Disk guard unit check via monkeypatched shutil.disk_usage
from collections import namedtuple
Usage = namedtuple("Usage", ["total", "used", "free"])
orig_du = mod.shutil.disk_usage
try:
    mod.shutil.disk_usage = lambda _p: Usage(10 * mod.GIB_BYTES, 8 * mod.GIB_BYTES, 2 * mod.GIB_BYTES)
    ok_low, free_low = mod.has_sufficient_disk(mod.Path("."), 3.0)
    assert not ok_low and abs(free_low - 2.0) < 1e-6
    mod.shutil.disk_usage = lambda _p: Usage(10 * mod.GIB_BYTES, 5 * mod.GIB_BYTES, int(4.5 * mod.GIB_BYTES))
    ok_hi, free_hi = mod.has_sufficient_disk(mod.Path("."), 3.0)
    assert ok_hi and abs(free_hi - 4.5) < 1e-6
finally:
    mod.shutil.disk_usage = orig_du
"#;
    let unit_out = Command::new("python")
        .args(["-c", py_unit])
        .arg(&rec_py)
        .output()
        .expect("run python offline unit tests");
    assert!(
        unit_out.status.success(),
        "python offline unit test failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&unit_out.stdout),
        String::from_utf8_lossy(&unit_out.stderr)
    );

    // 3. --dry-run-discovery --mock-discovery-json
    let tmp = TempDirGuard::new("recorder_dry_run");
    let mock_path = tmp.path.join("mock_discovery.json");
    let next_hr: i64 = 1_796_083_200_000;
    let mock_json = serde_json::json!({
        "next_hour_ms": next_hr,
        "instruments": [
            {"symbol": "TREAT1USDT", "contractType": "LinearPerpetual", "status": "Trading", "fundingInterval": "60"},
            {"symbol": "BTCUSDT", "contractType": "LinearPerpetual", "status": "Trading", "fundingInterval": "480"},
            {"symbol": "CTRLUSDT", "contractType": "LinearPerpetual", "status": "Trading", "fundingInterval": "480"}
        ],
        "tickers": [
            {"symbol": "TREAT1USDT", "fundingRate": "-0.0020", "nextFundingTime": next_hr.to_string(), "markPrice": "25.0", "turnover24h": "1000000"},
            {"symbol": "BTCUSDT", "fundingRate": "0.0001", "nextFundingTime": (next_hr + 3_600_000).to_string(), "markPrice": "65000.0", "turnover24h": "900000000"},
            {"symbol": "CTRLUSDT", "fundingRate": "0.00005", "nextFundingTime": next_hr.to_string(), "markPrice": "100.0", "turnover24h": "50000000"}
        ]
    });
    fs::write(
        &mock_path,
        serde_json::to_string_pretty(&mock_json).expect("mock json"),
    )
    .expect("write mock json");

    let dry_out = Command::new("python")
        .arg(&rec_py)
        .arg("--dry-run-discovery")
        .arg("--mock-discovery-json")
        .arg(&mock_path)
        .output()
        .expect("run --dry-run-discovery");
    let dry_stdout = String::from_utf8_lossy(&dry_out.stdout);
    let dry_stderr = String::from_utf8_lossy(&dry_out.stderr);
    assert!(
        dry_out.status.success(),
        "--dry-run-discovery failed:\nstdout:\n{dry_stdout}\nstderr:\n{dry_stderr}"
    );
    let parsed: serde_json::Value =
        serde_json::from_slice(&dry_out.stdout).expect("parse dry-run JSON");
    assert_eq!(parsed["fr_threshold_e8"], 120_000);
    assert_eq!(parsed["max_treatments"], 6);
    assert_eq!(parsed["treatment_count"], 1);
    assert_eq!(parsed["has_treatment"], true);
    assert_eq!(parsed["symbols"].as_array().map(|a| a.len()), Some(3));

    // 4. --max-treatments 2 on 4 treatments and --min-free-disk-gib 999999 safe skip
    let cap_mock_path = tmp.path.join("cap_mock.json");
    let cap_mock = serde_json::json!({
        "next_hour_ms": next_hr,
        "instruments": [
            {"symbol": "T1USDT", "contractType": "LinearPerpetual", "status": "Trading", "fundingInterval": "60"},
            {"symbol": "T2USDT", "contractType": "LinearPerpetual", "status": "Trading", "fundingInterval": "60"},
            {"symbol": "T3USDT", "contractType": "LinearPerpetual", "status": "Trading", "fundingInterval": "60"},
            {"symbol": "T4USDT", "contractType": "LinearPerpetual", "status": "Trading", "fundingInterval": "60"}
        ],
        "tickers": [
            {"symbol": "T1USDT", "fundingRate": "0.0015", "nextFundingTime": next_hr.to_string(), "markPrice": "10", "turnover24h": "100"},
            {"symbol": "T2USDT", "fundingRate": "-0.0040", "nextFundingTime": next_hr.to_string(), "markPrice": "10", "turnover24h": "100"},
            {"symbol": "T3USDT", "fundingRate": "0.0020", "nextFundingTime": next_hr.to_string(), "markPrice": "10", "turnover24h": "100"},
            {"symbol": "T4USDT", "fundingRate": "-0.0030", "nextFundingTime": next_hr.to_string(), "markPrice": "10", "turnover24h": "500"}
        ]
    });
    fs::write(
        &cap_mock_path,
        serde_json::to_string_pretty(&cap_mock).expect("cap mock"),
    )
    .expect("write cap mock");
    let cap_out = Command::new("python")
        .arg(&rec_py)
        .args([
            "--dry-run-discovery",
            "--max-treatments",
            "2",
            "--mock-discovery-json",
        ])
        .arg(&cap_mock_path)
        .output()
        .expect("run --max-treatments 2");
    assert!(cap_out.status.success());
    let cap_parsed: serde_json::Value =
        serde_json::from_slice(&cap_out.stdout).expect("parse capped discovery");
    assert_eq!(cap_parsed["treatment_count"], 2);
    assert_eq!(cap_parsed["symbols"][0]["symbol"], "T2USDT");
    assert_eq!(cap_parsed["symbols"][1]["symbol"], "T4USDT");

    let disk_out_dir = tmp.path.join("no_tape_here");
    let disk_out = Command::new("python")
        .arg(&rec_py)
        .args(["--out-dir"])
        .arg(&disk_out_dir)
        .args([
            "--smoke-seconds",
            "5",
            "--min-free-disk-gib",
            "999999",
            "--mock-discovery-json",
        ])
        .arg(&mock_path)
        .output()
        .expect("run disk guard skip");
    assert!(disk_out.status.success());
    let disk_json: serde_json::Value =
        serde_json::from_slice(&disk_out.stdout).expect("parse disk skip json");
    assert_eq!(disk_json["recorded"], false);
    assert_eq!(disk_json["reason"], "insufficient_disk_space");
    assert!(
        !disk_out_dir.exists(),
        "no tape directory may be created when disk low"
    );
}

#[test]
fn test_s1_blocks_impulsive_entry_during_supercritical_or_accelerating_hawkes() {
    let params = QviControllerParams::default();
    let base = QviMarketInput {
        expected_alpha_bps: 25.0,
        half_spread_bps: 1.0,
        l2_impact_bps: 0.5,
        taker_fee_bps: 5.5,
        maker_fee_bps: 2.0,
        sigma_bps: 5.0,
        tau_rem_sec: 30.0,
        inventory_ratio: 0.0,
        rho_t: 0.50,
        drho_dt: 0.05,
    };

    // 1. Accelerating Hawkes (drho_dt > 0) or flat (drho_dt == 0) blocks fresh S1 entry
    assert!(!matches!(
        decide_with_hawkes_gate(&params, &base, true),
        QviDecision::ImpulsiveTaker { .. }
    ));
    let zero_drho = QviMarketInput {
        drho_dt: 0.0,
        ..base
    };
    assert!(!matches!(
        decide_with_hawkes_gate(&params, &zero_drho, true),
        QviDecision::ImpulsiveTaker { .. }
    ));

    // 2. Supercritical Hawkes (rho_t >= 0.85) blocks S1 entry even if drho_dt < 0,
    // while S2/S3 ImpulsiveTaker (require_decel_on_open == false) passes and PassiveQuote cancels.
    let supercrit = QviMarketInput {
        rho_t: 0.85,
        drho_dt: -0.10,
        ..base
    };
    assert_eq!(
        decide_with_hawkes_gate(&params, &supercrit, true),
        QviDecision::Cancel {
            reason: CancelReason::CriticalHawkesRegime
        }
    );
    assert!(matches!(
        decide_with_hawkes_gate(&params, &supercrit, false),
        QviDecision::ImpulsiveTaker {
            direction: Direction::Long,
            ..
        }
    ));
    let supercrit_passive = QviMarketInput {
        expected_alpha_bps: 1.0,
        ..supercrit
    };
    assert_eq!(
        decide_with_hawkes_gate(&params, &supercrit_passive, false),
        QviDecision::Cancel {
            reason: CancelReason::CriticalHawkesRegime
        }
    );

    // 3. Subcritical + decelerating (rho_t < 0.85 && drho_dt < 0) permits S1 entry
    let decel_ok = QviMarketInput {
        rho_t: 0.50,
        drho_dt: -0.05,
        ..base
    };
    assert!(matches!(
        decide_with_hawkes_gate(&params, &decel_ok, true),
        QviDecision::ImpulsiveTaker {
            direction: Direction::Long,
            ..
        }
    ));

    // 4. Risk-reducing exit ALWAYS bypasses rho_crit and drho_dt >= 0
    let reduce_bypass = QviMarketInput {
        expected_alpha_bps: -25.0,
        inventory_ratio: 1.0,
        rho_t: 0.95,
        drho_dt: 0.50,
        ..base
    };
    assert!(matches!(
        decide_with_hawkes_gate(&params, &reduce_bypass, true),
        QviDecision::ImpulsiveTaker {
            direction: Direction::Short,
            ..
        }
    ));
    let increase_blocked = QviMarketInput {
        expected_alpha_bps: 30.0,
        inventory_ratio: 1.0,
        rho_t: 0.95,
        drho_dt: -0.10,
        ..base
    };
    assert_eq!(
        decide_with_hawkes_gate(&params, &increase_blocked, true),
        QviDecision::Cancel {
            reason: CancelReason::CriticalHawkesRegime
        }
    );

    // 5. E2E episode verification: S1 blocks on accelerating tick and enters only after decay tick
    let tmp = TempDirGuard::new("s1_hawkes_gate");
    let t_settle_ms: i64 = 1_796_094_000_000;
    let ts0 = t_settle_ms * 1_000_000;
    let sym = "KNIFEUSDT";
    let p99_98 = 9_998_000_000_i64;
    let p100 = 100 * SCALE_E8 as i64;
    let qty = 1_000 * SCALE_E8 as i64;
    let t_accel_l2 = ts0 + 200_000_000; // +0.2s: accelerating Hawkes (drho_dt > 0)
    let t_decay_l2 = ts0 + 2_000_000_000; // +2.0s: decelerating Hawkes (drho_dt < 0, rho_t < 0.85)

    let events = vec![
        ev(
            ts0 - 30_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::Ticker {
                mark_price_e8: Some(p100),
                index_price_e8: Some(p100),
                funding_rate_e8: Some(-200_000),
                next_funding_time_ms: Some(t_settle_ms),
                open_interest_e8: Some(qty),
            },
        ),
        ev(
            ts0 - 20_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Snapshot {
                seq: 1,
                u: 1,
                bids: vec![[p99_98, qty]],
                asks: vec![[p100, qty]],
            },
        ),
        // Post-settle Sell trade +0.1s causes strong -e_mech > 0 AND drho_dt > 0
        ev(
            ts0 + 100_000_000,
            Venue::Bybit,
            sym,
            TapePayload::Trade {
                price_e8: p100,
                qty_e8: 10_000 * SCALE_E8 as i64,
                side: Side::Sell,
                trade_id: "k1".to_owned(),
            },
        ),
        // Second Buy+Sell burst right before t_accel_l2 keeps drho_dt > 0 at t_accel_l2
        ev(
            t_accel_l2 - 1_000_000,
            Venue::Bybit,
            sym,
            TapePayload::Trade {
                price_e8: p100,
                qty_e8: 2_000 * SCALE_E8 as i64,
                side: Side::Sell,
                trade_id: "k2".to_owned(),
            },
        ),
        ev(
            t_accel_l2,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 2,
                u: 2,
                bids: vec![[p99_98, qty + 10]],
                asks: vec![],
            },
        ),
        ev(
            t_decay_l2,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 3,
                u: 3,
                bids: vec![[p99_98, qty + 20]],
                asks: vec![],
            },
        ),
        ev(
            ts0 + 5_000_000_000,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 4,
                u: 4,
                bids: vec![[p99_98, qty + 30]],
                asks: vec![],
            },
        ),
    ];

    let ep_dir = tmp.path.join("ep_knife");
    write_episode_dir(
        &ep_dir,
        "ep_knife",
        "2026-12-01T03:00:00Z",
        t_settle_ms,
        events,
        vec![sym_meta(sym, 1, -200_000, p100, false, false, false)],
        false,
    );
    let (rep, decs, _fills) = run_episode(&ep_dir, &SimConfig::default(), true).expect("run knife");
    assert_eq!(rep.max_abs_drift_e8, 0);
    assert!(
        !decs.iter().any(|d| d.variant_id.starts_with("S1_")
            && d.action == "entry"
            && d.ts_ns <= t_accel_l2),
        "S1 must block entry on accelerating Hawkes tick"
    );
    assert!(
        decs.iter().any(|d| d.variant_id.starts_with("S1_")
            && d.action == "entry"
            && d.ts_ns >= t_decay_l2),
        "S1 must allow entry once Hawkes decelerates"
    );
}

#[test]
fn test_phase_0_2_binance_streams_bbo_dedup_and_skew_audit() {
    let root = repo_root();
    let rec_py = root.join("scripts").join("record_qvi_funding_l2.py");
    let aud_py = root.join("scripts").join("audit_qvi_tape.py");
    let tmp = TempDirGuard::new("phase_0_2");

    // 1 & 2. Verify Binance split URLs, parallel WS tasks, BBO dedup, lossless aggTrade,
    // and ticker exclusion from manifest max_clock_skew_ms.
    let py_verify = r#"
import asyncio
import gzip
import importlib.util
import json
import pathlib
import sys
import time

spec = importlib.util.spec_from_file_location("record_qvi_funding_l2", sys.argv[1])
assert spec is not None and spec.loader is not None
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

tmp_dir = pathlib.Path(sys.argv[2])

# (a) Exact split URL constants and CLI defaults
assert mod.BINANCE_WS_PUBLIC_BASE == "wss://fstream.binance.com/public/stream?streams="
assert mod.BINANCE_WS_MARKET_BASE == "wss://fstream.binance.com/market/stream?streams="
assert not hasattr(mod, "BINANCE_WS_BASE")

parser = mod.build_arg_parser()
assert parser.parse_args([]).bbo_qty_throttle_ms == 250
assert parser.parse_args(["--bbo-qty-throttle-ms", "0"]).bbo_qty_throttle_ms == 0

# (b) Independent parallel WS stream tasks connect to exact /public/stream and /market/stream URLs
def make_meta(sym: str, has_oracle: bool = True) -> dict:
    return {
        "symbol": sym,
        "funding_interval_hours": 1,
        "predicted_fr": -0.002,
        "predicted_fr_e8": -200_000,
        "settled_fr": None,
        "settled_fr_e8": None,
        "mark_price_settle_e8": 5_000_000_000_000,
        "is_control": False,
        "is_anchor_btc": sym == "BTCUSDT",
        "l2_corrupted": False,
        "l2_gap_count": 0,
        "has_binance_oracle": has_oracle,
    }

seen_urls: list[str] = []
orig_ws_cls = mod.AsyncWebSocketClient

class MockWsClient:
    def __init__(self, url: str, connect_timeout: float = 15.0) -> None:
        self.url = url
        self._delivered = False

    async def connect(self) -> None:
        seen_urls.append(self.url)

    async def send_text(self, text: str) -> None:
        return None

    async def recv_text(self, timeout: float | None = None) -> str | None:
        if not self._delivered:
            self._delivered = True
            await asyncio.sleep(0.01)
            return "{}"
        await asyncio.sleep(0.05)
        return None

    async def close(self) -> None:
        return None

mod.AsyncWebSocketClient = MockWsClient
try:
    async def check_parallel_ws() -> None:
        rec_ws = mod.EpisodeRecorder(
            out_dir=tmp_dir,
            episode_id="ws_check",
            cluster_hour_utc="2026-12-04T00:00:00Z",
            t_settle_ms=1_796_342_400_000,
            window_start_ms=1_796_342_040_000,
            window_end_ms=1_796_343_000_000,
            symbols_meta=[make_meta("BTCUSDT"), make_meta("SOLUSDT")],
            is_smoke=True,
        )
        async def stopper() -> None:
            for _ in range(100):
                if len(seen_urls) >= 3:
                    break
                await asyncio.sleep(0.01)
            rec_ws.request_stop()

        stopper_task = asyncio.create_task(stopper())
        await rec_ws.record(["BTCUSDT", "SOLUSDT"])
        await stopper_task

    asyncio.run(check_parallel_ws())
finally:
    mod.AsyncWebSocketClient = orig_ws_cls

expected_pub = "wss://fstream.binance.com/public/stream?streams=btcusdt@bookTicker/solusdt@bookTicker"
expected_mkt = "wss://fstream.binance.com/market/stream?streams=btcusdt@aggTrade/solusdt@aggTrade"
assert expected_pub in seen_urls, f"missing public bookTicker URL in {seen_urls}"
assert expected_mkt in seen_urls, f"missing market aggTrade URL in {seen_urls}"

# Also verify individual task coroutines build exact URLs
seen_direct: list[str] = []
class MockDirectClient(MockWsClient):
    async def connect(self) -> None:
        seen_direct.append(self.url)
        rec_direct.request_stop()

mod.AsyncWebSocketClient = MockDirectClient
try:
    rec_direct = mod.EpisodeRecorder(
        out_dir=tmp_dir,
        episode_id="ws_direct",
        cluster_hour_utc="2026-12-04T00:00:00Z",
        t_settle_ms=1_796_342_400_000,
        window_start_ms=1_796_342_040_000,
        window_end_ms=1_796_343_000_000,
        symbols_meta=[make_meta("BTCUSDT"), make_meta("SOLUSDT")],
        is_smoke=True,
    )
    asyncio.run(rec_direct._run_binance_bbo_ws(["BTCUSDT", "SOLUSDT"]))
    rec_direct._stop_event.clear()
    asyncio.run(rec_direct._run_binance_agg_ws(["BTCUSDT", "SOLUSDT"]))
finally:
    mod.AsyncWebSocketClient = orig_ws_cls

assert seen_direct == [expected_pub, expected_mkt], f"unexpected direct URLs: {seen_direct}"

# (c) BBO deduplication (250ms default) + 100% lossless aggTrade
def feed_bbo(rec, sym: str, ts_ms: int, bid: str, bqty: str, ask: str, aqty: str, uid: int) -> None:
    msg = {
        "stream": f"{sym.lower()}@bookTicker",
        "data": {
            "s": sym,
            "T": ts_ms,
            "b": bid,
            "B": bqty,
            "a": ask,
            "A": aqty,
            "u": uid,
        },
    }
    rec._handle_binance_message(json.dumps(msg))

def feed_agg(rec, sym: str, ts_ms: int, px: str, qty: str, is_buyer_maker: bool, agg_id: int) -> None:
    msg = {
        "stream": f"{sym.lower()}@aggTrade",
        "data": {
            "s": sym,
            "T": ts_ms,
            "p": px,
            "q": qty,
            "m": is_buyer_maker,
            "a": agg_id,
        },
    }
    rec._handle_binance_message(json.dumps(msg))

t0 = int(time.time() * 1000) - 1000
rec_dedup = mod.EpisodeRecorder(
    out_dir=tmp_dir,
    episode_id="dedup_250",
    cluster_hour_utc="2026-12-04T00:00:00Z",
    t_settle_ms=1_796_342_400_000,
    window_start_ms=1_796_342_040_000,
    window_end_ms=1_796_343_000_000,
    symbols_meta=[make_meta("BTCUSDT"), make_meta("SOLUSDT")],
    is_smoke=True,
    bbo_qty_throttle_ms=250,
)
rec_dedup._gz_file = gzip.open(rec_dedup.tape_path, "wb", compresslevel=6)
try:
    feed_bbo(rec_dedup, "BTCUSDT", t0 + 0, "50000.0", "1.0", "50001.0", "1.0", 1)
    feed_bbo(rec_dedup, "BTCUSDT", t0 + 50, "50000.0", "2.0", "50001.0", "1.0", 2)
    feed_bbo(rec_dedup, "BTCUSDT", t0 + 249, "50000.0", "2.0", "50001.0", "3.0", 3)
    feed_bbo(rec_dedup, "BTCUSDT", t0 + 250, "50000.0", "4.0", "50001.0", "3.0", 4)
    feed_bbo(rec_dedup, "BTCUSDT", t0 + 300, "50000.0", "5.0", "50001.0", "3.0", 5)
    feed_bbo(rec_dedup, "BTCUSDT", t0 + 310, "50000.5", "5.0", "50001.0", "3.0", 6)
    feed_bbo(rec_dedup, "BTCUSDT", t0 + 320, "50000.5", "5.0", "50001.5", "3.0", 7)
    feed_bbo(rec_dedup, "BTCUSDT", t0 + 400, "50000.5", "6.0", "50001.5", "4.0", 8)
    feed_bbo(rec_dedup, "BTCUSDT", t0 + 570, "50000.5", "7.0", "50001.5", "4.0", 9)
    feed_bbo(rec_dedup, "SOLUSDT", t0 + 10, "150.0", "10.0", "150.1", "10.0", 101)

    for idx, dt_ms in enumerate((0, 0, 1, 1, 2)):
        feed_agg(rec_dedup, "BTCUSDT", t0 + dt_ms, "50000.5", "0.25", idx % 2 == 0, 501 + idx)
finally:
    rec_dedup._gz_file.close()
    rec_dedup._gz_file = None

with gzip.open(rec_dedup.tape_path, "rt", encoding="utf-8") as fh:
    evs = [json.loads(line) for line in fh]

btc_uids = [e["payload"]["update_id"] for e in evs if e["kind"] == "binance_book_ticker" and e["symbol"] == "BTCUSDT"]
sol_uids = [e["payload"]["update_id"] for e in evs if e["kind"] == "binance_book_ticker" and e["symbol"] == "SOLUSDT"]
agg_ids = [e["payload"]["agg_id"] for e in evs if e["kind"] == "binance_agg_trade"]
assert btc_uids == [1, 4, 6, 7, 9], f"unexpected BTC BBO update_ids: {btc_uids}"
assert sol_uids == [101], f"unexpected SOL BBO update_ids: {sol_uids}"
assert agg_ids == [501, 502, 503, 504, 505], f"aggTrade must never be filtered: {agg_ids}"

# (d) bbo_qty_throttle_ms=0 disables filtering completely
rec_nothrottle = mod.EpisodeRecorder(
    out_dir=tmp_dir,
    episode_id="dedup_0",
    cluster_hour_utc="2026-12-04T00:00:00Z",
    t_settle_ms=1_796_342_400_000,
    window_start_ms=1_796_342_040_000,
    window_end_ms=1_796_343_000_000,
    symbols_meta=[make_meta("BTCUSDT")],
    is_smoke=True,
    bbo_qty_throttle_ms=0,
)
rec_nothrottle._gz_file = gzip.open(rec_nothrottle.tape_path, "wb", compresslevel=6)
try:
    feed_bbo(rec_nothrottle, "BTCUSDT", t0 + 0, "50000.0", "1.0", "50001.0", "1.0", 10)
    feed_bbo(rec_nothrottle, "BTCUSDT", t0 + 10, "50000.0", "2.0", "50001.0", "1.0", 11)
    feed_bbo(rec_nothrottle, "BTCUSDT", t0 + 20, "50000.0", "3.0", "50001.0", "1.0", 12)
finally:
    rec_nothrottle._gz_file.close()
    rec_nothrottle._gz_file = None

with gzip.open(rec_nothrottle.tape_path, "rt", encoding="utf-8") as fh:
    nt_uids = [json.loads(line)["payload"]["update_id"] for line in fh]
assert nt_uids == [10, 11, 12], f"throttle=0 failed: {nt_uids}"

# (e) ticker excluded from max_clock_skew_ms while realtime l2_delta included
rec_skew = mod.EpisodeRecorder(
    out_dir=tmp_dir,
    episode_id="skew_excl",
    cluster_hour_utc="2026-12-04T00:00:00Z",
    t_settle_ms=1_796_342_400_000,
    window_start_ms=1_796_342_040_000,
    window_end_ms=1_796_343_000_000,
    symbols_meta=[make_meta("BTCUSDT", has_oracle=False)],
    is_smoke=True,
)
rec_skew._gz_file = gzip.open(rec_skew.tape_path, "wb", compresslevel=6)
try:
    now_ms = int(time.time() * 1000)
    rec_skew._handle_bybit_message(json.dumps({
        "topic": "tickers.BTCUSDT",
        "ts": now_ms - 3500,
        "data": {"symbol": "BTCUSDT", "markPrice": "50000.0", "fundingRate": "0.0001"},
    }))
    rec_skew._handle_bybit_message(json.dumps({
        "topic": "orderbook.50.BTCUSDT",
        "type": "snapshot",
        "ts": now_ms - 50,
        "data": {"seq": 1, "u": 1, "b": [["50000.0", "1.0"]], "a": [["50001.0", "1.0"]]},
    }))
finally:
    rec_skew._gz_file.close()
    rec_skew._gz_file = None

assert rec_skew.max_clock_skew_ms < 1000, f"ticker contaminated max_clock_skew_ms: {rec_skew.max_clock_skew_ms}"
assert rec_skew.max_clock_skew_ms >= 40, f"expected realtime l2 skew >= 40ms, got {rec_skew.max_clock_skew_ms}"
"#;

    let py_out = Command::new("python")
        .args(["-c", py_verify])
        .arg(&rec_py)
        .arg(tmp.path.join("py_work"))
        .output()
        .expect("run python phase 0.2 unit test");
    assert!(
        py_out.status.success(),
        "phase 0.2 python test failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&py_out.stdout),
        String::from_utf8_lossy(&py_out.stderr)
    );

    // 3. Audit tests: ticker skew vs realtime skew separation + binance_agg_trade summary/warnings
    let ev_skew =
        |recv_ns: i64, exch_ms: i64, venue: Venue, symbol: &str, body: TapePayload| TapeEvent {
            v: 1,
            recv_ns,
            exch_ms,
            venue,
            symbol: symbol.to_owned(),
            body,
        };

    let t_settle_ms: i64 = 1_796_342_400_000;
    let ts0_ns = t_settle_ms * 1_000_000;
    let p99 = 99 * SCALE_E8 as i64;
    let p100 = 100 * SCALE_E8 as i64;
    let qty = 10 * SCALE_E8 as i64;

    let base_events = |ticker_skew_ms: i64, l2_skew_ms: i64, include_agg: bool| -> Vec<TapeEvent> {
        let r1 = ts0_ns - 50_000_000_000;
        let r2 = ts0_ns - 40_000_000_000;
        let r3 = ts0_ns + 1_000_000_000;
        let r4 = ts0_ns + 2_000_000_000;
        let mut list = vec![
            ev_skew(
                r1,
                (r1 / 1_000_000) - ticker_skew_ms,
                Venue::Bybit,
                "BTCUSDT",
                TapePayload::Ticker {
                    mark_price_e8: Some(p100),
                    index_price_e8: Some(p100),
                    funding_rate_e8: Some(5_000),
                    next_funding_time_ms: Some(t_settle_ms),
                    open_interest_e8: Some(qty),
                },
            ),
            ev_skew(
                r2,
                r2 / 1_000_000,
                Venue::Bybit,
                "BTCUSDT",
                TapePayload::L2Snapshot {
                    seq: 1,
                    u: 1,
                    bids: vec![[p99, qty]],
                    asks: vec![[p100, qty]],
                },
            ),
            ev_skew(
                r3,
                (r3 / 1_000_000) - l2_skew_ms,
                Venue::Bybit,
                "BTCUSDT",
                TapePayload::L2Delta {
                    seq: 2,
                    u: 2,
                    bids: vec![[p99, qty + 1]],
                    asks: vec![],
                },
            ),
        ];
        if include_agg {
            list.push(ev_skew(
                r4,
                r4 / 1_000_000,
                Venue::Binance,
                "BTCUSDT",
                TapePayload::BinanceAggTrade {
                    price_e8: p100,
                    qty_e8: qty,
                    side: Side::Buy,
                    agg_id: 7001,
                },
            ));
        }
        list
    };

    // Ep 1: ticker skew = 3500ms, realtime skew = 0ms, oracle=true, agg_trade=1 -> PASS
    let ep1 = tmp.path.join("ep_ticker_3500_ok");
    write_episode_dir(
        &ep1,
        "ep_ticker_3500_ok",
        "2026-12-04T00:00:00Z",
        t_settle_ms,
        base_events(3500, 0, true),
        vec![sym_meta("BTCUSDT", 8, 5_000, p100, false, true, true)],
        true,
    );
    let ep1_json_out = Command::new("python")
        .arg(&aud_py)
        .args([
            "--max-skew-ms",
            "2000",
            "--max-ticker-skew-ms",
            "10000",
            "--json",
        ])
        .arg(&ep1)
        .output()
        .expect("audit ep1 json");
    assert!(
        ep1_json_out.status.success(),
        "ep1 failed: {}",
        String::from_utf8_lossy(&ep1_json_out.stdout)
    );
    let ep1_val: serde_json::Value =
        serde_json::from_slice(&ep1_json_out.stdout).expect("parse ep1 json");
    assert_eq!(ep1_val["status"], "PASS");
    assert_eq!(ep1_val["episodes"][0]["max_observed_skew_ms"], 0);
    assert_eq!(ep1_val["episodes"][0]["max_observed_ticker_skew_ms"], 3500);
    assert_eq!(ep1_val["episodes"][0]["binance_agg_trade_count"], 1);
    assert_eq!(ep1_val["episodes"][0]["warnings"], serde_json::json!([]));

    let ep1_txt_out = Command::new("python")
        .arg(&aud_py)
        .args(["--max-skew-ms", "2000", "--max-ticker-skew-ms", "10000"])
        .arg(&ep1)
        .output()
        .expect("audit ep1 text");
    assert!(ep1_txt_out.status.success());
    let ep1_txt = String::from_utf8_lossy(&ep1_txt_out.stdout);
    assert!(ep1_txt.contains("binance_agg_trade=1"), "{ep1_txt}");
    assert!(ep1_txt.contains("ticker_skew_max=3500ms"), "{ep1_txt}");

    // Ep 2: ticker skew = 10500ms -> FAIL under default --max-ticker-skew-ms 10000
    let ep2 = tmp.path.join("ep_ticker_10500_fail");
    write_episode_dir(
        &ep2,
        "ep_ticker_10500_fail",
        "2026-12-04T00:00:00Z",
        t_settle_ms,
        base_events(10_500, 0, true),
        vec![sym_meta("BTCUSDT", 8, 5_000, p100, false, true, true)],
        false,
    );
    let ep2_out = Command::new("python")
        .arg(&aud_py)
        .arg("--json")
        .arg(&ep2)
        .output()
        .expect("audit ep2");
    assert!(
        !ep2_out.status.success(),
        "ep2 must FAIL on ticker skew 10500ms"
    );
    let ep2_txt = String::from_utf8_lossy(&ep2_out.stdout);
    assert!(
        ep2_txt.contains("ticker clock skew 10500ms > 10000ms"),
        "{ep2_txt}"
    );

    // Ep 3: l2_delta skew = 2500ms -> FAIL under --max-skew-ms 2000 --max-ticker-skew-ms 10000
    let ep3 = tmp.path.join("ep_l2_2500_fail");
    write_episode_dir(
        &ep3,
        "ep_l2_2500_fail",
        "2026-12-04T00:00:00Z",
        t_settle_ms,
        base_events(0, 2500, true),
        vec![sym_meta("BTCUSDT", 8, 5_000, p100, false, true, true)],
        false,
    );
    let ep3_out = Command::new("python")
        .arg(&aud_py)
        .args([
            "--max-skew-ms",
            "2000",
            "--max-ticker-skew-ms",
            "10000",
            "--json",
        ])
        .arg(&ep3)
        .output()
        .expect("audit ep3");
    assert!(
        !ep3_out.status.success(),
        "ep3 must FAIL on l2_delta skew 2500ms"
    );
    let ep3_txt = String::from_utf8_lossy(&ep3_out.stdout);
    assert!(ep3_txt.contains("clock skew 2500ms > 2000ms"), "{ep3_txt}");

    // Ep 4: has_binance_oracle=true & binance_agg_trade=0 -> PASS with warning
    let ep4 = tmp.path.join("ep_oracle_warn");
    write_episode_dir(
        &ep4,
        "ep_oracle_warn",
        "2026-12-04T00:00:00Z",
        t_settle_ms,
        base_events(0, 0, false),
        vec![sym_meta("BTCUSDT", 8, 5_000, p100, false, true, true)],
        false,
    );
    let ep4_out = Command::new("python")
        .arg(&aud_py)
        .arg(&ep4)
        .output()
        .expect("audit ep4");
    assert!(ep4_out.status.success(), "ep4 must PASS with warning only");
    let ep4_txt = String::from_utf8_lossy(&ep4_out.stdout);
    assert!(ep4_txt.contains("binance_agg_trade=0"), "{ep4_txt}");
    assert!(ep4_txt.contains("[warn]"), "{ep4_txt}");

    // Ep 5: has_binance_oracle=false & binance_agg_trade=0 -> PASS with no warnings
    let ep5 = tmp.path.join("ep_no_oracle_ok");
    write_episode_dir(
        &ep5,
        "ep_no_oracle_ok",
        "2026-12-04T00:00:00Z",
        t_settle_ms,
        base_events(0, 0, false),
        vec![sym_meta("BTCUSDT", 8, 5_000, p100, false, true, false)],
        false,
    );
    let ep5_out = Command::new("python")
        .arg(&aud_py)
        .arg("--json")
        .arg(&ep5)
        .output()
        .expect("audit ep5");
    assert!(ep5_out.status.success());
    let ep5_val: serde_json::Value =
        serde_json::from_slice(&ep5_out.stdout).expect("parse ep5 json");
    assert_eq!(ep5_val["episodes"][0]["warnings"], serde_json::json!([]));
}

#[test]
fn test_ws_skew_no_time_machine_fill() {
    let tmp = TempDirGuard::new("ws_skew_dual_clock");
    let t_settle_ms: i64 = 1_796_371_200_000;
    let ts0 = t_settle_ms * 1_000_000;
    let ev_dc =
        |recv_dt_ms: i64, exch_dt_ms: i64, venue: Venue, symbol: &str, body: TapePayload| {
            TapeEvent {
                v: 1,
                recv_ns: ts0 + recv_dt_ms * 1_000_000,
                exch_ms: t_settle_ms + exch_dt_ms,
                venue,
                symbol: symbol.to_owned(),
                body,
            }
        };

    let p98 = 98 * SCALE_E8 as i64;
    let p98_02 = 9_802_000_000_i64;
    let p99_98 = 9_998_000_000_i64;
    let p100 = 100 * SCALE_E8 as i64;
    let qty = 1_000 * SCALE_E8 as i64;
    let mut events = Vec::new();

    for (idx, sym) in ["SKEWUSDT", "DELAYSETUSDT"].iter().enumerate() {
        let dt = idx as i64;
        events.push(ev_dc(
            -30_000 + dt,
            -30_000 + dt,
            Venue::Bybit,
            sym,
            TapePayload::Ticker {
                mark_price_e8: Some(p100),
                index_price_e8: Some(p100),
                funding_rate_e8: Some(-2_000_000),
                next_funding_time_ms: Some(t_settle_ms),
                open_interest_e8: Some(qty),
            },
        ));
        events.push(ev_dc(
            -20_000 + dt,
            -20_000 + dt,
            Venue::Bybit,
            sym,
            TapePayload::L2Snapshot {
                seq: 1,
                u: 1,
                bids: vec![[p99_98, qty]],
                asks: vec![[p100, qty]],
            },
        ));
        events.push(ev_dc(
            -15_000 + dt,
            -15_000 + dt,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 2,
                u: 2,
                bids: vec![[p99_98, qty + 1]],
                asks: vec![],
            },
        ));
        events.push(ev_dc(
            -5_000 + dt,
            -5_000 + dt,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 3,
                u: 3,
                bids: vec![[p99_98, qty + 2]],
                asks: vec![],
            },
        ));
        events.push(ev_dc(
            -2_000 + dt,
            -2_000 + dt,
            Venue::Bybit,
            sym,
            TapePayload::L2Delta {
                seq: 4,
                u: 4,
                bids: vec![[p99_98, qty + 3]],
                asks: vec![],
            },
        ));
    }

    // SKEWUSDT: settled by Bybit trade at exch_dt = +1ms, then delayed WS L2 books arrive.
    events.push(ev_dc(
        5,
        1,
        Venue::Bybit,
        "SKEWUSDT",
        TapePayload::Trade {
            price_e8: p100,
            qty_e8: 100 * SCALE_E8 as i64,
            side: Side::Buy,
            trade_id: "skew-settle".to_owned(),
        },
    ));
    events.push(ev_dc(
        10,
        -10,
        Venue::Bybit,
        "SKEWUSDT",
        TapePayload::L2Delta {
            seq: 5,
            u: 5,
            bids: vec![[p99_98, qty + 4]],
            asks: vec![],
        },
    ));
    events.push(ev_dc(
        80,
        -5,
        Venue::Bybit,
        "SKEWUSDT",
        TapePayload::L2Delta {
            seq: 6,
            u: 6,
            bids: vec![[p99_98, qty + 5]],
            asks: vec![],
        },
    ));
    events.push(ev_dc(
        900,
        100,
        Venue::Bybit,
        "SKEWUSDT",
        TapePayload::L2Delta {
            seq: 7,
            u: 7,
            bids: vec![[p99_98, 0], [p98, qty]],
            asks: vec![[p100, 0], [p98_02, qty]],
        },
    ));
    events.push(ev_dc(
        1_100,
        300,
        Venue::Bybit,
        "SKEWUSDT",
        TapePayload::L2Delta {
            seq: 8,
            u: 8,
            bids: vec![[p98, qty + 1]],
            asks: vec![],
        },
    ));

    // DELAYSETUSDT: Binance post-settle event must NOT trigger Bybit settlement or S1/S2 entry.
    events.push(ev_dc(
        5,
        5,
        Venue::Binance,
        "DELAYSETUSDT",
        TapePayload::BinanceAggTrade {
            price_e8: p100,
            qty_e8: 100 * SCALE_E8 as i64,
            side: Side::Buy,
            agg_id: 5001,
        },
    ));
    events.push(ev_dc(
        20,
        -20,
        Venue::Bybit,
        "DELAYSETUSDT",
        TapePayload::Trade {
            price_e8: p100,
            qty_e8: 10_000 * SCALE_E8 as i64,
            side: Side::Sell,
            trade_id: "delay-pre-trade".to_owned(),
        },
    ));
    events.push(ev_dc(
        80,
        -5,
        Venue::Bybit,
        "DELAYSETUSDT",
        TapePayload::L2Delta {
            seq: 5,
            u: 5,
            bids: vec![[p99_98, qty + 4]],
            asks: vec![],
        },
    ));
    events.push(ev_dc(
        900,
        100,
        Venue::Bybit,
        "DELAYSETUSDT",
        TapePayload::L2Delta {
            seq: 6,
            u: 6,
            bids: vec![[p99_98, 0], [p98, qty]],
            asks: vec![[p100, 0], [p98_02, qty]],
        },
    ));
    events.push(ev_dc(
        1_250,
        1_200,
        Venue::Bybit,
        "DELAYSETUSDT",
        TapePayload::L2Delta {
            seq: 7,
            u: 7,
            bids: vec![[p98, qty + 1]],
            asks: vec![],
        },
    ));

    let ep_dir = tmp.path.join("ep_ws_skew");
    write_episode_dir(
        &ep_dir,
        "ep_ws_skew",
        "2026-12-04T08:00:00Z",
        t_settle_ms,
        events,
        vec![
            sym_meta("SKEWUSDT", 1, -200_000, p100, false, false, false),
            sym_meta("DELAYSETUSDT", 1, -200_000, p100, false, false, true),
        ],
        false,
    );

    let (rep, decs, fills) = run_episode(&ep_dir, &SimConfig::default(), true).expect("run ep");
    assert_eq!(rep.max_abs_drift_e8, 0);
    assert_eq!(rep.valid_treatment_symbols, 2);

    for ft in &fills {
        assert!(
            ft.exec_ns >= ft.release_ns && ft.exec_exch_ns >= ft.release_ns,
            "dual-clock invariant violated on {} {:?} {}: exec_ns={} exec_exch_ns={} release_ns={}",
            ft.symbol,
            ft.profile_id,
            ft.variant_id,
            ft.exec_ns,
            ft.exec_exch_ns,
            ft.release_ns
        );
    }

    for s3_id in ["S3_10s", "S3_60s", "S3_180s"] {
        let f50 = fills
            .iter()
            .find(|f| {
                f.symbol == "SKEWUSDT"
                    && f.profile_id == ExecutionProfileId::Vip0Rtt50ms
                    && f.variant_id == s3_id
                    && f.reason == "exit"
            })
            .expect("SKEWUSDT vip0_rtt50ms exit");
        assert_eq!(f50.submit_ns, ts0 + 10_000_000);
        assert_eq!(f50.release_ns, ts0 + 60_000_000);
        assert_eq!(f50.exec_ns, ts0 + 900_000_000);
        assert_eq!(f50.exec_exch_ns, ts0 + 100_000_000);
        assert_eq!(f50.fill.price_e8.0, i128::from(p98));

        for pid in [ExecutionProfileId::DiagZero, ExecutionProfileId::Vip0Rtt5ms] {
            let f = fills
                .iter()
                .find(|f| {
                    f.symbol == "SKEWUSDT"
                        && f.profile_id == pid
                        && f.variant_id == s3_id
                        && f.reason == "exit"
                })
                .expect("SKEWUSDT fast exit");
            assert_eq!(f.exec_ns, ts0 + 900_000_000);
            assert_eq!(f.exec_exch_ns, ts0 + 100_000_000);
            assert_eq!(f.fill.price_e8.0, i128::from(p98));
        }

        let f250 = fills
            .iter()
            .find(|f| {
                f.symbol == "SKEWUSDT"
                    && f.profile_id == ExecutionProfileId::Vip0Rtt250ms
                    && f.variant_id == s3_id
                    && f.reason == "exit"
            })
            .expect("SKEWUSDT vip0_rtt250ms exit");
        assert_eq!(f250.exec_ns, ts0 + 1_100_000_000);
        assert_eq!(f250.exec_exch_ns, ts0 + 300_000_000);
        assert_eq!(f250.fill.price_e8.0, i128::from(p98));

        let fd50 = fills
            .iter()
            .find(|f| {
                f.symbol == "DELAYSETUSDT"
                    && f.profile_id == ExecutionProfileId::Vip0Rtt50ms
                    && f.variant_id == s3_id
                    && f.reason == "exit"
            })
            .expect("DELAYSETUSDT vip0_rtt50ms exit");
        assert_eq!(fd50.submit_ns, ts0 + 900_000_000);
        assert_eq!(fd50.exec_ns, ts0 + 1_250_000_000);
        assert_eq!(fd50.exec_exch_ns, ts0 + 1_200_000_000);
        assert_eq!(fd50.fill.price_e8.0, i128::from(p98));
    }

    assert!(
        !decs.iter().any(|d| d.symbol == "DELAYSETUSDT"
            && (d.variant_id.starts_with("S1_") || d.variant_id.starts_with("S2_"))
            && d.action == "entry"
            && d.ts_ns <= ts0 + 80_000_000),
        "S1/S2 must not open before Bybit settlement reaches exch_ms >= t_settle_ms"
    );
}

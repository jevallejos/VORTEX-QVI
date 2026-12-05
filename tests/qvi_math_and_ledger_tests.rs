use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use vortex_qvi::application::falsifier_qvi::run_episode;
use vortex_qvi::application::sim_types::{build_scan_report, SimConfig};
use vortex_qvi::domain::error::QviError;
use vortex_qvi::domain::fees::{
    compute_fee_ceil_e8, compute_funding_cashflow_e8, VIP0_MAKER_FEE_E8, VIP0_TAKER_FEE_E8,
};
use vortex_qvi::domain::ledger::AccountLedger;
use vortex_qvi::domain::normal_dist::{normal_cdf, normal_inv_cdf};
use vortex_qvi::domain::orderbook_l2::L2Book50;
use vortex_qvi::domain::qvi_controller::{
    decide, decide_with_hawkes_gate, CancelReason, QviControllerParams, QviDecision, QviMarketInput,
};
use vortex_qvi::domain::stats::{
    evaluate_profile_grid, t_crit_for_m, GateVerdict, VariantEvalInput, ALPHA_FWER, M_CUM,
};
use vortex_qvi::domain::tim_hawkes::{HawkesTimState, TimHawkesParams, BASELINE_TAU_SEC};
use vortex_qvi::domain::types::{
    Direction, NotionalE8, PriceE8, QtyE8, RateE8, Side, TapeEvent, TapePayload, Venue, SCALE_E8,
};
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
        let path = std::env::temp_dir().join(format!("vortex_qvi_math_{prefix}_{pid}_{id}"));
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

fn hand_floor_div(numer: i128, denom: i128) -> i128 {
    assert!(denom > 0);
    let q = numer / denom;
    let r = numer % denom;
    if r != 0 && ((numer < 0) != (denom < 0)) {
        q - 1
    } else {
        q
    }
}

fn hand_ceil_div_nonneg(numer: i128, denom: i128) -> i128 {
    assert!(numer >= 0 && denom > 0);
    if numer == 0 {
        0
    } else {
        (numer + denom - 1) / denom
    }
}

#[test]
fn test_funding_4_quadrants_and_zero_drift() {
    let p_100 = PriceE8(100 * SCALE_E8);
    let q_pos = QtyE8(2 * SCALE_E8);
    let q_neg = QtyE8(-2 * SCALE_E8);
    let fr_pos = RateE8(150_000); // +15 bps
    let fr_neg = RateE8(-150_000); // -15 bps

    // (a) Long (+q) with fr > 0 => pays negative cashflow: -2 * 100 * 0.0015 = -0.30 USD
    let cf_a = compute_funding_cashflow_e8(q_pos, p_100, fr_pos).expect("quadrant a");
    assert_eq!(cf_a.0, -30_000_000);
    assert!(cf_a.0 < 0);

    // (b) Long (+q) with fr < 0 => receives positive cashflow: +0.30 USD
    let cf_b = compute_funding_cashflow_e8(q_pos, p_100, fr_neg).expect("quadrant b");
    assert_eq!(cf_b.0, 30_000_000);
    assert!(cf_b.0 > 0);

    // (c) Short (-q) with fr > 0 => receives positive cashflow: +0.30 USD
    let cf_c = compute_funding_cashflow_e8(q_neg, p_100, fr_pos).expect("quadrant c");
    assert_eq!(cf_c.0, 30_000_000);
    assert!(cf_c.0 > 0);

    // (d) Short (-q) with fr < 0 => pays negative cashflow: -0.30 USD
    let cf_d = compute_funding_cashflow_e8(q_neg, p_100, fr_neg).expect("quadrant d");
    assert_eq!(cf_d.0, -30_000_000);
    assert!(cf_d.0 < 0);

    // Fractional-satoshi conservative rounding (floor toward -infinity).
    let denom_e16 = SCALE_E8 * SCALE_E8;
    let q_frac = 100_000_001_i128; // 1.00000001
    let p_frac = 10_000_000_003_i128; // 100.00000003
    let fr_frac = 150_001_i128; // 15.0001 bps
                                // Exact product = 150_001_001_555_300_000_450_003; / 1e16 = 15_000_100.15553...
    let exact_pos_numer = q_frac * p_frac * fr_frac;
    assert_eq!(hand_floor_div(-exact_pos_numer, denom_e16), -15_000_101);
    assert_eq!(hand_floor_div(exact_pos_numer, denom_e16), 15_000_100);

    let f_a = compute_funding_cashflow_e8(QtyE8(q_frac), PriceE8(p_frac), RateE8(fr_frac))
        .expect("frac long pos fr");
    assert_eq!(f_a.0, -15_000_101); // pays 1 extra satoshi
    let f_b = compute_funding_cashflow_e8(QtyE8(q_frac), PriceE8(p_frac), RateE8(-fr_frac))
        .expect("frac long neg fr");
    assert_eq!(f_b.0, 15_000_100); // receives floor
    let f_c = compute_funding_cashflow_e8(QtyE8(-q_frac), PriceE8(p_frac), RateE8(fr_frac))
        .expect("frac short pos fr");
    assert_eq!(f_c.0, 15_000_100); // receives floor
    let f_d = compute_funding_cashflow_e8(QtyE8(-q_frac), PriceE8(p_frac), RateE8(-fr_frac))
        .expect("frac short neg fr");
    assert_eq!(f_d.0, -15_000_101); // pays 1 extra satoshi

    // Sub-satoshi case: -0.15241481342784 => -1, +0.15241481342784 => 0.
    let tiny_q = QtyE8(100);
    let tiny_p = PriceE8(123_456_789);
    let tiny_fr = RateE8(123_456);
    assert_eq!(
        compute_funding_cashflow_e8(tiny_q, tiny_p, tiny_fr)
            .expect("subsat neg")
            .0,
        -1
    );
    assert_eq!(
        compute_funding_cashflow_e8(QtyE8(-100), tiny_p, tiny_fr)
            .expect("subsat pos")
            .0,
        0
    );

    // Extreme 128-bit hi/lo overflow fallback path (pos_e8 * mark_price_e8 > i128::MAX):
    // pos = -(10^20 + 1), mark = 10^20 + 1 => exact product * fr = -(10^40 + 2*10^20 + 1) * fr
    // For fr = +1: -( - (10^40 + 2*10^20 + 1) ) / 10^16 = 10^24 + 20_000 + 10^-16 => floor = 10^24 + 20_000
    // For fr = -1: -(10^40 + 2*10^20 + 1) / 10^16 = -(10^24 + 20_000 + 10^-16) => floor = -(10^24 + 20_001)
    let huge_neg_q = QtyE8(-100_000_000_000_000_000_001_i128);
    let huge_p = PriceE8(100_000_000_000_000_000_001_i128);
    let exp_hi_pos = 1_000_000_000_000_000_000_000_000_i128 + 20_000;
    assert_eq!(
        compute_funding_cashflow_e8(huge_neg_q, huge_p, RateE8(1))
            .expect("hi lo pos")
            .0,
        exp_hi_pos
    );
    assert_eq!(
        compute_funding_cashflow_e8(huge_neg_q, huge_p, RateE8(-1))
            .expect("hi lo neg")
            .0,
        -(exp_hi_pos + 1)
    );

    // VIP-0 ceil fee checks: 2.0 bps maker / 5.5 bps taker on fractional notional.
    assert_eq!(VIP0_MAKER_FEE_E8.0, 20_000);
    assert_eq!(VIP0_TAKER_FEE_E8.0, 55_000);
    let odd_notional = NotionalE8(100_000_000_001); // $1000.00000001
    let maker_fee = compute_fee_ceil_e8(odd_notional, VIP0_MAKER_FEE_E8).expect("maker fee");
    let taker_fee = compute_fee_ceil_e8(odd_notional, VIP0_TAKER_FEE_E8).expect("taker fee");
    assert_eq!(maker_fee.0, 20_000_001);
    assert_eq!(taker_fee.0, 55_000_001);

    // Full ledger lifecycle: open Long -> funding -> partial close -> flip Long->Short -> funding -> full close.
    let initial_cash = 10_000 * SCALE_E8;
    let mut ledger = AccountLedger::new(NotionalE8(initial_cash)).expect("ledger");

    // 1. Open Long 3.0 @ $100.00000001 with VIP0 Taker
    let p1 = PriceE8(10_000_000_001);
    let q1 = QtyE8(3 * SCALE_E8);
    let r1 = ledger
        .apply_fill(1_000, Side::Buy, p1, q1, VIP0_TAKER_FEE_E8)
        .expect("fill 1");
    let n1 = hand_ceil_div_nonneg(p1.0 * q1.0, SCALE_E8);
    let fee1 = hand_ceil_div_nonneg(n1 * 55_000, SCALE_E8);
    assert_eq!(n1, 30_000_000_003);
    assert_eq!(fee1, 16_500_001);
    assert_eq!(r1.notional_e8.0, n1);
    assert_eq!(r1.fee_e8.0, fee1);
    assert_eq!(r1.realized_pnl_e8.0, 0);
    assert_eq!(r1.drift_e8, 0);
    assert_eq!(ledger.max_abs_drift_e8(), 0);
    assert_eq!(ledger.pos_e8().0, 3 * SCALE_E8);

    // 2. Funding on +3.0 @ mark $100.00, fr = +15 bps => CF = -0.45 USD = -45_000_000 E8
    let f1 = ledger.apply_funding(p_100, fr_pos).expect("funding 1");
    assert_eq!(f1.0, -45_000_000);
    assert_eq!(ledger.max_abs_drift_e8(), 0);

    // 3. Partial close: Sell 1.0 @ $102.00 with VIP0 Maker
    let p2 = PriceE8(102 * SCALE_E8);
    let q2 = QtyE8(SCALE_E8);
    let r2 = ledger
        .apply_fill(2_000, Side::Sell, p2, q2, VIP0_MAKER_FEE_E8)
        .expect("fill 2");
    let n2 = 10_200_000_000_i128;
    let fee2 = hand_ceil_div_nonneg(n2 * 20_000, SCALE_E8);
    let closed2 = n1 / 3; // 10_000_000_001
    let pnl2 = n2 - closed2; // +199_999_999
    assert_eq!(fee2, 2_040_000);
    assert_eq!(r2.notional_e8.0, n2);
    assert_eq!(r2.fee_e8.0, fee2);
    assert_eq!(r2.realized_pnl_e8.0, pnl2);
    assert_eq!(r2.drift_e8, 0);
    assert_eq!(ledger.max_abs_drift_e8(), 0);
    assert_eq!(ledger.pos_e8().0, 2 * SCALE_E8);

    // 4. Flip Long (+2.0) -> Short (-3.0): Sell 5.0 @ $101.00 with VIP0 Taker
    let p3 = PriceE8(101 * SCALE_E8);
    let q3 = QtyE8(5 * SCALE_E8);
    let r3 = ledger
        .apply_fill(3_000, Side::Sell, p3, q3, VIP0_TAKER_FEE_E8)
        .expect("fill 3 flip");
    let n3 = 50_500_000_000_i128;
    let fee3 = hand_ceil_div_nonneg(n3 * 55_000, SCALE_E8);
    let close_n3 = (n3 * 2) / 5; // 20_200_000_000
    let rem_open_cost2 = n1 - closed2; // 20_000_000_002
    let pnl3 = close_n3 - rem_open_cost2; // +199_999_998
    assert_eq!(r3.fee_e8.0, fee3);
    assert_eq!(r3.realized_pnl_e8.0, pnl3);
    assert_eq!(r3.drift_e8, 0);
    assert_eq!(ledger.max_abs_drift_e8(), 0);
    assert_eq!(ledger.pos_e8().0, -3 * SCALE_E8);

    // 5. Funding on Short (-3.0) @ mark $100.00, fr = -10 bps => CF = -(-3)*100*(-0.001) = -0.30 USD
    let f2 = ledger
        .apply_funding(p_100, RateE8(-100_000))
        .expect("funding 2");
    assert_eq!(f2.0, -30_000_000);
    assert_eq!(ledger.max_abs_drift_e8(), 0);

    // 6. Full close: Buy 3.0 @ $99.00 with VIP0 Taker
    let p4 = PriceE8(99 * SCALE_E8);
    let q4 = QtyE8(3 * SCALE_E8);
    let r4 = ledger
        .apply_fill(4_000, Side::Buy, p4, q4, VIP0_TAKER_FEE_E8)
        .expect("fill 4 close");
    let n4 = 29_700_000_000_i128;
    let fee4 = hand_ceil_div_nonneg(n4 * 55_000, SCALE_E8);
    let short_cost = n3 - close_n3; // 30_300_000_000
    let pnl4 = short_cost - n4; // +600_000_000
    assert_eq!(r4.fee_e8.0, fee4);
    assert_eq!(r4.realized_pnl_e8.0, pnl4);
    assert_eq!(r4.drift_e8, 0);

    assert_eq!(ledger.pos_e8(), QtyE8::ZERO);
    assert_eq!(ledger.max_abs_drift_e8(), 0);
    let total_realized = pnl2 + pnl3 + pnl4;
    let total_fees = fee1 + fee2 + fee3 + fee4;
    let total_funding = f1.0 + f2.0;
    assert_eq!(ledger.realized_pnl_e8().0, total_realized);
    assert_eq!(ledger.cum_fees_e8().0, total_fees);
    assert_eq!(ledger.cum_funding_e8().0, total_funding);
    assert_eq!(
        ledger.net_pnl_e8().0,
        total_realized - total_fees + total_funding
    );
    assert_eq!(ledger.cash_e8().0 - initial_cash, ledger.net_pnl_e8().0);
}

#[test]
fn test_l2_5level_vwap_crossed_and_exhaustion() {
    let mut book = L2Book50::new("TESTUSDT");
    let bids = [
        [99 * 100_000_000_i64, 100_000_000_i64],
        [98 * 100_000_000_i64, 200_000_000_i64],
        [97 * 100_000_000_i64, 300_000_000_i64],
        [96 * 100_000_000_i64, 400_000_000_i64],
        [95 * 100_000_000_i64, 500_000_000_i64],
    ];
    let asks = [
        [100 * 100_000_000_i64, 100_000_000_i64],
        [101 * 100_000_000_i64, 200_000_000_i64],
        [102 * 100_000_000_i64, 300_000_000_i64],
        [103 * 100_000_000_i64, 400_000_000_i64],
        [104 * 100_000_000_i64, 500_000_000_i64],
    ];
    book.apply_snapshot(1, 10, 1_000, &bids, &asks)
        .expect("snapshot");
    assert_eq!(book.last_exch_ms(), 1_000);
    assert!(!book.is_corrupted());
    assert!(book.is_initialized());

    // Exact 4.5-level Buy sweep: 1 + 2 + 3 + 4 + 2.5 = 12.5 units
    // Notional = 1*100 + 2*101 + 3*102 + 4*103 + 2.5*104 = 1280.0 USD; VWAP = 1280/12.5 = $102.40
    let target_4_5 = QtyE8(1_250_000_000);
    let buy_exact = book.sweep_vwap(Side::Buy, target_4_5).expect("buy 4.5");
    assert_eq!(buy_exact.filled_e8.0, 1_250_000_000);
    assert_eq!(buy_exact.notional_e8.0, 128_000_000_000);
    assert_eq!(buy_exact.vwap_e8.0, 10_240_000_000);
    assert_eq!(buy_exact.levels_used, 5);
    assert!(!buy_exact.depth_exhausted);

    // Exact 4.5-level Sell sweep: 1*99 + 2*98 + 3*97 + 4*96 + 2.5*95 = 1207.5 USD; VWAP = $96.60
    let sell_exact = book.sweep_vwap(Side::Sell, target_4_5).expect("sell 4.5");
    assert_eq!(sell_exact.filled_e8.0, 1_250_000_000);
    assert_eq!(sell_exact.notional_e8.0, 120_750_000_000);
    assert_eq!(sell_exact.vwap_e8.0, 9_660_000_000);
    assert_eq!(sell_exact.levels_used, 5);
    assert!(!sell_exact.depth_exhausted);

    // Directional rounding verification with +1 satoshi qty across 4.5 levels
    let target_4_5_plus_1 = QtyE8(1_250_000_001);
    let buy_round = book
        .sweep_vwap(Side::Buy, target_4_5_plus_1)
        .expect("buy round");
    assert_eq!(buy_round.notional_e8.0, 128_000_000_104);
    assert_eq!(
        buy_round.vwap_e8.0,
        hand_ceil_div_nonneg(128_000_000_104 * SCALE_E8, 1_250_000_001)
    );
    assert_eq!(buy_round.vwap_e8.0, 10_240_000_001);

    let sell_round = book
        .sweep_vwap(Side::Sell, target_4_5_plus_1)
        .expect("sell round");
    assert_eq!(sell_round.notional_e8.0, 120_750_000_095);
    assert_eq!(
        sell_round.vwap_e8.0,
        hand_floor_div(120_750_000_095 * SCALE_E8, 1_250_000_001)
    );
    assert_eq!(sell_round.vwap_e8.0, 9_659_999_999);

    // Depth exhaustion: sweep 20.0 > 15.0 available on both sides
    let total_avail = 1_500_000_000_i128;
    let total_ask_notional = (100 + 202 + 306 + 412 + 520) * SCALE_E8; // 1540 USD
    let buy_exh = book
        .sweep_vwap(Side::Buy, QtyE8(2_000_000_000))
        .expect("buy exhaust");
    assert!(buy_exh.depth_exhausted);
    assert_eq!(buy_exh.filled_e8.0, total_avail);
    assert_eq!(buy_exh.notional_e8.0, total_ask_notional);
    assert_eq!(buy_exh.levels_used, 5);
    assert_eq!(
        buy_exh.vwap_e8.0,
        hand_ceil_div_nonneg(total_ask_notional * SCALE_E8, total_avail)
    );

    let total_bid_notional = (99 + 196 + 291 + 384 + 475) * SCALE_E8; // 1445 USD
    let sell_exh = book
        .sweep_vwap(Side::Sell, QtyE8(2_000_000_000))
        .expect("sell exhaust");
    assert!(sell_exh.depth_exhausted);
    assert_eq!(sell_exh.filled_e8.0, total_avail);
    assert_eq!(sell_exh.notional_e8.0, total_bid_notional);
    assert_eq!(sell_exh.levels_used, 5);
    assert_eq!(
        sell_exh.vwap_e8.0,
        hand_floor_div(total_bid_notional * SCALE_E8, total_avail)
    );

    // Crossed delta: best_bid == best_ask ($100.00 >= $100.00) must fail closed & corrupt book
    let err_delta = book
        .apply_delta(2, 11, 1_001, &[[100 * 100_000_000_i64, 50_000_000]], &[])
        .expect_err("crossed delta");
    assert!(matches!(
        err_delta,
        QviError::CrossedOrderBook {
            bid_e8: 10_000_000_000,
            ask_e8: 10_000_000_000,
            ..
        }
    ));
    assert!(book.is_corrupted());
    assert!(book.best_bid().is_none());
    assert!(book.best_ask().is_none());
    assert!(book.mid_f64().is_none());
    assert!(matches!(
        book.apply_delta(3, 12, 1_002, &[], &[]),
        Err(QviError::CorruptedBook(_))
    ));
    assert!(matches!(
        book.sweep_vwap(Side::Buy, QtyE8(100_000_000)),
        Err(QviError::CorruptedBook(_))
    ));

    // Crossed snapshot: best_bid > best_ask ($101 > $100) must also fail closed & corrupt book
    let mut crossed_snap = L2Book50::new("CROSSUSDT");
    let err_snap = crossed_snap
        .apply_snapshot(
            1,
            1,
            1_000,
            &[[101 * 100_000_000_i64, 100_000_000]],
            &[[100 * 100_000_000_i64, 100_000_000]],
        )
        .expect_err("crossed snapshot");
    assert!(matches!(err_snap, QviError::CrossedOrderBook { .. }));
    assert!(crossed_snap.is_corrupted());
    assert!(matches!(
        crossed_snap.sweep_vwap(Side::Sell, QtyE8(100_000_000)),
        Err(QviError::CorruptedBook(_))
    ));
}

#[test]
fn test_hawkes_tim_analytic_closed_form() {
    let params = TimHawkesParams::default();
    let mut state = HawkesTimState::new(params).expect("init hawkes");

    let t0_ns: i64 = 1_700_000_000_000_000_000;
    let t1_ns: i64 = t0_ns + 500_000_000; // t0 + 0.50s
    let t2_ns: i64 = t0_ns + 1_250_000_000; // t0 + 1.25s
    let t3_ns: i64 = t0_ns + 2_000_000_000; // t0 + 2.00s

    let assert_close = |actual: f64, expected: f64, label: &str| {
        let diff = (actual - expected).abs();
        assert!(
            diff < 1e-12,
            "{label}: actual={actual:.15}, expected={expected:.15}, diff={diff:.3e}"
        );
    };

    // t0: initial quiescent state
    let dt0 = state.advance_time(t0_ns).expect("t0");
    assert_close(dt0, 0.0, "dt0");
    assert_close(state.lambda_pos, params.mu_pos, "t0 lambda_pos");
    assert_close(state.lambda_neg, params.mu_neg, "t0 lambda_neg");
    assert_close(state.rho_t, 0.0, "t0 rho_t");
    assert_close(state.i_trans, 0.0, "t0 i_trans");
    assert_close(state.i_perm_lead, 0.0, "t0 i_perm_lead");
    assert_close(state.e_mech, 0.0, "t0 e_mech");

    // t1 = t0 + 0.5s: Bybit Buy trade $40,000
    let v1 = 40_000.0;
    state
        .on_bybit_trade(t1_ns, Side::Buy, v1)
        .expect("t1 bybit buy");
    let mag1 = (v1 / params.v_ref_usd).sqrt();
    let r_pos_1 = params.alpha_self_fast + params.alpha_self_slow;
    let r_neg_1 = params.alpha_cross_fast + params.alpha_cross_slow;
    let lp_1 = params.mu_pos + r_pos_1;
    let ln_1 = params.mu_neg + r_neg_1;
    let rho_1 = (r_pos_1 + r_neg_1) / (lp_1 + ln_1);
    let it_1 = mag1 * (params.tim_c_fast + params.tim_c_slow);
    assert_close(state.lambda_pos, lp_1, "t1 lambda_pos");
    assert_close(state.lambda_neg, ln_1, "t1 lambda_neg");
    assert_close(state.rho_t, rho_1, "t1 rho_t");
    assert_close(state.i_trans, it_1, "t1 i_trans");
    assert_close(state.i_perm_lead, 0.0, "t1 i_perm_lead");
    assert_close(state.e_mech, it_1, "t1 e_mech");

    // t2 = t0 + 1.25s: Binance Buy trade $90,000 (dt since t1 = 0.75s)
    let v2 = 90_000.0;
    state
        .on_binance_trade(t2_ns, Side::Buy, v2)
        .expect("t2 binance buy");
    let dt_2_1 = 0.75_f64;
    let r_fast_2 = (-params.beta_fast * dt_2_1).exp();
    let r_slow_2 = (-params.beta_slow * dt_2_1).exp();
    let r_pos_2 = params.alpha_self_fast * r_fast_2 + params.alpha_self_slow * r_slow_2;
    let r_neg_2 = params.alpha_cross_fast * r_fast_2 + params.alpha_cross_slow * r_slow_2;
    let lp_2 = params.mu_pos + r_pos_2;
    let ln_2 = params.mu_neg + r_neg_2;
    let rho_2 = (r_pos_2 + r_neg_2) / (lp_2 + ln_2);
    let it_2 = mag1
        * (params.tim_c_fast * (-params.tim_kappa_fast * dt_2_1).exp()
            + params.tim_c_slow * (-params.tim_kappa_slow * dt_2_1).exp());
    let perm_2 = (v2 / params.v_ref_usd).sqrt() * params.lead_c;
    let emech_2 = it_2 - params.beta_lead * perm_2;
    assert_close(state.lambda_pos, lp_2, "t2 lambda_pos");
    assert_close(state.lambda_neg, ln_2, "t2 lambda_neg");
    assert_close(state.rho_t, rho_2, "t2 rho_t");
    assert_close(state.i_trans, it_2, "t2 i_trans");
    assert_close(state.i_perm_lead, perm_2, "t2 i_perm_lead");
    assert_close(state.e_mech, emech_2, "t2 e_mech");

    // t3 = t0 + 2.0s: Bybit Sell liquidation $10,000 => Buy pressure (side.opposite())
    let v3 = 10_000.0;
    state
        .on_liquidation(t3_ns, Side::Sell, v3)
        .expect("t3 sell liquidation");
    let dt_3_1 = 1.50_f64;
    let dt_3_2 = 0.75_f64;
    // Closed-form superposition from t1 and t3 (both Buy excitation) and t2 (Binance Buy)
    let r_fast_3 = (-params.beta_fast * dt_3_1).exp() + 1.0;
    let r_slow_3 = (-params.beta_slow * dt_3_1).exp() + 1.0;
    let r_pos_3 = params.alpha_self_fast * r_fast_3 + params.alpha_self_slow * r_slow_3;
    let r_neg_3 = params.alpha_cross_fast * r_fast_3 + params.alpha_cross_slow * r_slow_3;
    let lp_3 = params.mu_pos + r_pos_3;
    let ln_3 = params.mu_neg + r_neg_3;
    let rho_3 = (r_pos_3 + r_neg_3) / (lp_3 + ln_3);
    let mag3 = (v3 / params.v_ref_usd).sqrt();
    let it_3 = mag1
        * (params.tim_c_fast * (-params.tim_kappa_fast * dt_3_1).exp()
            + params.tim_c_slow * (-params.tim_kappa_slow * dt_3_1).exp())
        + mag3 * (params.tim_c_fast + params.tim_c_slow);
    let perm_3 =
        (v2 / params.v_ref_usd).sqrt() * params.lead_c * (-params.lead_kappa * dt_3_2).exp();
    let emech_3 = it_3 - params.beta_lead * perm_3;

    assert_close(state.lambda_pos, lp_3, "t3 lambda_pos");
    assert_close(state.lambda_neg, ln_3, "t3 lambda_neg");
    assert_close(state.rho_t, rho_3, "t3 rho_t");
    assert_close(state.i_trans, it_3, "t3 i_trans");
    assert_close(state.i_perm_lead, perm_3, "t3 i_perm_lead");
    assert_close(state.e_mech, emech_3, "t3 e_mech");

    // Non-monotonic timestamp and invalid notionals must fail closed.
    assert!(matches!(
        state.advance_time(t3_ns - 1),
        Err(QviError::NonMonotonicTimestamp { .. })
    ));
    assert!(matches!(
        state.on_bybit_trade(t3_ns, Side::Buy, 0.0),
        Err(QviError::InvalidMathInput(_))
    ));
    assert!(matches!(
        state.on_bybit_trade(t3_ns, Side::Sell, -50.0),
        Err(QviError::InvalidMathInput(_))
    ));
    assert!(matches!(
        state.on_binance_trade(t3_ns, Side::Buy, f64::NAN),
        Err(QviError::InvalidMathInput(_))
    ));
}

#[test]
fn test_qvi_controller_impulsive_boundary_and_cancels() {
    let params = QviControllerParams::default();
    let base = QviMarketInput {
        expected_alpha_bps: 12.0,
        half_spread_bps: 15.0,
        l2_impact_bps: 1.0,
        taker_fee_bps: 5.5,
        maker_fee_bps: 2.0,
        sigma_bps: 10.0,
        tau_rem_sec: 20.0,
        inventory_ratio: 1.0,
        rho_t: 0.1,
        drho_dt: 0.0,
    };

    // Independent boundary values for quadratic finite difference:
    // impulse_cost = 15.0 + 5.5 + 1.0 = 21.5
    // quad_k = 0.0005 * 10^2 * 20 = 1.0
    // g_long = alpha - quad_k * (1.0 + 0.5) = alpha - 1.5
    // g_short = -alpha - quad_k * (-1.0 + 0.5) = -alpha + 0.5
    let impulse_cost = base.half_spread_bps + base.taker_fee_bps + base.l2_impact_bps;
    let quad_k = params.gamma_risk * base.sigma_bps * base.sigma_bps * base.tau_rem_sec;
    let long_pen = quad_k * (base.inventory_ratio + 0.5);
    let short_pen = quad_k * (-base.inventory_ratio + 0.5);
    assert!((impulse_cost - 21.5).abs() < 1e-12);
    assert!((long_pen - 1.5).abs() < 1e-12);
    assert!((short_pen - (-0.5)).abs() < 1e-12);

    // g_long slightly BELOW impulse_cost (21.4 < 21.5 => alpha = 22.9) => PassiveQuote
    let below_input = QviMarketInput {
        expected_alpha_bps: impulse_cost - 0.1 + long_pen,
        ..base
    };
    let dec_below = decide(&params, &below_input);
    assert!(!matches!(dec_below, QviDecision::ImpulsiveTaker { .. }));
    assert!(matches!(dec_below, QviDecision::PassiveQuote { .. }));

    // g_long slightly ABOVE impulse_cost (21.6 > 21.5 => alpha = 23.1) => ImpulsiveTaker Long
    let above_pos = QviMarketInput {
        expected_alpha_bps: impulse_cost + 0.1 + long_pen,
        ..base
    };
    match decide(&params, &above_pos) {
        QviDecision::ImpulsiveTaker {
            direction,
            edge_bps,
            net_advantage_bps,
        } => {
            assert_eq!(direction, Direction::Long);
            assert!((edge_bps - 21.6).abs() < 1e-12);
            assert!((net_advantage_bps - 0.1).abs() < 1e-12);
        }
        other => panic!("expected ImpulsiveTaker Long, got {other:?}"),
    }

    // g_short slightly ABOVE impulse_cost (21.75 > 21.5 => -alpha - (-0.5) = 21.75 => alpha = -21.25)
    let above_neg = QviMarketInput {
        expected_alpha_bps: -(impulse_cost + 0.25 + short_pen),
        ..base
    };
    match decide(&params, &above_neg) {
        QviDecision::ImpulsiveTaker {
            direction,
            edge_bps,
            net_advantage_bps,
        } => {
            assert_eq!(direction, Direction::Short);
            assert!((edge_bps - 21.75).abs() < 1e-12);
            assert!((net_advantage_bps - 0.25).abs() < 1e-12);
        }
        other => panic!("expected ImpulsiveTaker Short, got {other:?}"),
    }

    // Critical Hawkes (rho_t >= rho_crit_cancel) blocks S1 and cancels PassiveQuote,
    // while permitting S2/S3 ImpulsiveTaker (require_decel_on_open == false) and reducing exits.
    let crit_open = QviMarketInput {
        expected_alpha_bps: 30.0,
        inventory_ratio: 0.0,
        rho_t: params.rho_crit_cancel,
        ..base
    };
    assert!(matches!(
        decide_with_hawkes_gate(&params, &crit_open, false),
        QviDecision::ImpulsiveTaker {
            direction: Direction::Long,
            ..
        }
    ));
    let crit_open_s1 = QviMarketInput {
        drho_dt: -0.10,
        ..crit_open
    };
    assert_eq!(
        decide_with_hawkes_gate(&params, &crit_open_s1, true),
        QviDecision::Cancel {
            reason: CancelReason::CriticalHawkesRegime
        }
    );
    let crit_passive = QviMarketInput {
        expected_alpha_bps: 10.0, // below impulse_cost = 21.5 -> passive region
        inventory_ratio: 0.0,
        rho_t: params.rho_crit_cancel,
        ..base
    };
    assert_eq!(
        decide_with_hawkes_gate(&params, &crit_passive, false),
        QviDecision::Cancel {
            reason: CancelReason::CriticalHawkesRegime
        }
    );
    assert_eq!(
        decide(&params, &crit_passive),
        QviDecision::Cancel {
            reason: CancelReason::CriticalHawkesRegime
        }
    );
    let crit_reduce = QviMarketInput {
        expected_alpha_bps: -25.0,
        inventory_ratio: 1.0,
        rho_t: params.rho_crit_cancel,
        ..base
    };
    assert!(matches!(
        decide_with_hawkes_gate(&params, &crit_reduce, false),
        QviDecision::ImpulsiveTaker {
            direction: Direction::Short,
            ..
        }
    ));
    assert!(matches!(
        decide_with_hawkes_gate(&params, &crit_reduce, true),
        QviDecision::ImpulsiveTaker {
            direction: Direction::Short,
            ..
        }
    ));

    // Elevated adverse selection => Cancel(AdverseSelectionDominates)
    let adv_sel = QviMarketInput {
        expected_alpha_bps: 5.0,
        half_spread_bps: 2.5,
        rho_t: 0.6,
        drho_dt: 1.0,
        ..base
    };
    assert_eq!(
        decide(&params, &adv_sel),
        QviDecision::Cancel {
            reason: CancelReason::AdverseSelectionDominates
        }
    );

    // NaN market input => fail-closed Cancel(InvalidMarketInput)
    let nan_input = QviMarketInput {
        expected_alpha_bps: f64::NAN,
        ..base
    };
    assert_eq!(
        decide(&params, &nan_input),
        QviDecision::Cancel {
            reason: CancelReason::InvalidMarketInput
        }
    );
}

#[test]
fn test_stats_utc_clustering_tcrit311_and_binding_gates() {
    // 1. t_crit_for_m(311, 0.01) in (4.1570, 4.1580) and normal_inv_cdf(normal_cdf(z)) < 1e-12
    let t_crit_311 = t_crit_for_m(M_CUM, ALPHA_FWER).expect("t_crit_311");
    assert!(
        t_crit_311 > 4.1570 && t_crit_311 < 4.1580,
        "unexpected t_crit_311: {t_crit_311}"
    );
    for z in [-6.2, -5.5, -3.1, -1.25, 0.0, 0.85, 2.75, 3.8] {
        let rt = normal_inv_cdf(normal_cdf(z)).expect("inv_cdf");
        assert!(
            (rt - z).abs() < 1e-12,
            "roundtrip mismatch at z={z}: rt={rt}"
        );
    }
    let tail_err = (normal_cdf(-t_crit_311) - ALPHA_FWER / (2.0 * M_CUM as f64)).abs();
    assert!(tail_err < 1e-15, "t_crit_311 tail err={tail_err}");

    // 2. UTC cluster aggregation via run_episode + build_scan_report:
    //    1 episode with 10 treatment symbols MUST count as n_clusters == 1 (NOT 10!).
    let tmp = TempDirGuard::new("utc_cluster");
    let ep_dir = tmp.path.join("20261201_0000Z");
    fs::create_dir_all(&ep_dir).expect("ep dir");

    let t_settle_ms: i64 = 1_796_083_200_000;
    let t0_ns = t_settle_ms * 1_000_000;
    let mut events = Vec::new();
    let mut syms_meta = Vec::new();
    for idx in 0..10_usize {
        let sym = format!("TREAT{idx}USDT");
        let ts_base = t0_ns - 60_000_000_000 + (idx as i64) * 1_000_000;
        events.push(TapeEvent {
            v: 1,
            recv_ns: ts_base,
            exch_ms: ts_base / 1_000_000,
            venue: Venue::Bybit,
            symbol: sym.clone(),
            body: TapePayload::Ticker {
                mark_price_e8: Some(100 * SCALE_E8 as i64),
                index_price_e8: Some(100 * SCALE_E8 as i64),
                funding_rate_e8: Some(-2_000_000),
                next_funding_time_ms: Some(t_settle_ms),
                open_interest_e8: Some(1000 * SCALE_E8 as i64),
            },
        });
        events.push(TapeEvent {
            v: 1,
            recv_ns: ts_base + 500_000,
            exch_ms: (ts_base + 500_000) / 1_000_000,
            venue: Venue::Bybit,
            symbol: sym.clone(),
            body: TapePayload::L2Snapshot {
                seq: 1,
                u: 1,
                bids: vec![[9_999_000_000, 100 * SCALE_E8 as i64]],
                asks: vec![[10_000_000_000, 100 * SCALE_E8 as i64]],
            },
        });
        syms_meta.push(SymbolManifest {
            symbol: sym,
            funding_interval_hours: 1,
            predicted_fr: -0.0020,
            predicted_fr_e8: -200_000,
            settled_fr: Some(-0.0020),
            settled_fr_e8: Some(-200_000),
            mark_price_settle_e8: Some(100 * SCALE_E8 as i64),
            is_control: false,
            is_anchor_btc: false,
            l2_corrupted: false,
            l2_gap_count: 0,
            has_binance_oracle: false,
        });
    }
    let post_ns = t0_ns + 5_000_000_000;
    events.push(TapeEvent {
        v: 1,
        recv_ns: post_ns,
        exch_ms: post_ns / 1_000_000,
        venue: Venue::Bybit,
        symbol: "TREAT0USDT".to_owned(),
        body: TapePayload::Ticker {
            mark_price_e8: Some(100 * SCALE_E8 as i64),
            index_price_e8: None,
            funding_rate_e8: None,
            next_funding_time_ms: None,
            open_interest_e8: None,
        },
    });
    events.sort_by_key(|e| e.recv_ns);

    let tape_path = ep_dir.join("events.jsonl");
    let mut jsonl = String::new();
    for ev in &events {
        jsonl.push_str(&serde_json::to_string(ev).expect("serialize ev"));
        jsonl.push('\n');
    }
    fs::write(&tape_path, jsonl.as_bytes()).expect("write tape");
    let sha = sha256_file_hex(&tape_path).expect("sha");
    let manifest = EpisodeManifest {
        schema_version: 1,
        episode_id: "20261201_0000Z".to_owned(),
        cluster_hour_utc: "2026-12-01T00:00:00Z".to_owned(),
        t_settle_ms,
        window_start_ms: t_settle_ms - 360_000,
        window_end_ms: t_settle_ms + 600_000,
        tape_file: "events.jsonl".to_owned(),
        sha256: sha,
        event_count: events.len() as u64,
        max_clock_skew_ms: 0,
        symbols: syms_meta,
    };
    fs::write(
        ep_dir.join("manifest.json"),
        serde_json::to_string_pretty(&manifest).expect("manifest"),
    )
    .expect("write manifest");

    let (ep_rep, decs, fills) = run_episode(&ep_dir, &SimConfig::default(), false).expect("run ep");
    assert_eq!(ep_rep.valid_treatment_symbols, 10);
    let scan_rep = build_scan_report(vec![ep_rep], decs, fills).expect("scan report");
    for prof in &scan_rep.profiles {
        for var in &prof.variants {
            assert_eq!(
                var.n_clusters, 1,
                "10 symbols in 1 episode must aggregate to n_clusters == 1"
            );
        }
    }

    // 3. 30 positive clusters: binding => Pass, non-binding => DiagnosticOnly
    let cluster_30: Vec<f64> = (0..30)
        .map(|i| match i % 3 {
            0 => 10.0,
            1 => 12.0,
            _ => 14.0,
        })
        .collect();
    let h0_pattern = [1.0, 1.5, -1.0, -1.3, 0.2, -0.3];
    let h0_benign_30: Vec<f64> = (0..30).map(|i| h0_pattern[i % h0_pattern.len()]).collect();

    let binding_res = evaluate_profile_grid(&[VariantEvalInput {
        variant_id: "S1_30s".to_owned(),
        is_binding: true,
        max_abs_drift_e8: 0,
        cluster_returns_bps: cluster_30.clone(),
        h0_returns_bps: h0_benign_30.clone(),
    }])
    .expect("binding grid");
    assert_eq!(binding_res.len(), 1);
    assert!(binding_res[0].t_hac > 5.0);
    assert!(binding_res[0].mean_bps > 0.0 && binding_res[0].median_bps > 0.0);
    assert!(binding_res[0].h1_mean_bps > 0.0 && binding_res[0].h2_mean_bps > 0.0);
    assert!(binding_res[0].h0_t_hac < 2.0 && binding_res[0].h0_control_passed);
    assert!(binding_res[0].holm_passed);
    assert!(binding_res[0].dsr_311 >= 0.95);
    assert_eq!(binding_res[0].verdict, GateVerdict::Pass);

    let non_binding_res = evaluate_profile_grid(&[
        VariantEvalInput {
            variant_id: "DiagZero".to_owned(),
            is_binding: false,
            max_abs_drift_e8: 0,
            cluster_returns_bps: cluster_30.clone(),
            h0_returns_bps: h0_benign_30.clone(),
        },
        VariantEvalInput {
            variant_id: "VIP0_RTT5ms".to_owned(),
            is_binding: false,
            max_abs_drift_e8: 0,
            cluster_returns_bps: cluster_30.clone(),
            h0_returns_bps: h0_benign_30.clone(),
        },
        VariantEvalInput {
            variant_id: "VIP0_RTT250ms".to_owned(),
            is_binding: false,
            max_abs_drift_e8: 0,
            cluster_returns_bps: cluster_30.clone(),
            h0_returns_bps: h0_benign_30.clone(),
        },
    ])
    .expect("non-binding grid");
    for rep in &non_binding_res {
        assert_eq!(rep.verdict, GateVerdict::DiagnosticOnly);
    }

    // 4. Fail-closed cases: n < 20, drift != 0, excessive H0 t-stat, zero-variance returns
    let fail_cases = evaluate_profile_grid(&[
        VariantEvalInput {
            variant_id: "too_few".to_owned(),
            is_binding: true,
            max_abs_drift_e8: 0,
            cluster_returns_bps: cluster_30[..19].to_vec(),
            h0_returns_bps: h0_benign_30[..19].to_vec(),
        },
        VariantEvalInput {
            variant_id: "drift_nonzero".to_owned(),
            is_binding: true,
            max_abs_drift_e8: 1,
            cluster_returns_bps: cluster_30.clone(),
            h0_returns_bps: h0_benign_30.clone(),
        },
        VariantEvalInput {
            variant_id: "h0_contaminated".to_owned(),
            is_binding: true,
            max_abs_drift_e8: 0,
            cluster_returns_bps: cluster_30,
            h0_returns_bps: (0..30).map(|i| 8.0 + (i % 3) as f64 * 0.5).collect(),
        },
        VariantEvalInput {
            variant_id: "zero_var".to_owned(),
            is_binding: true,
            max_abs_drift_e8: 0,
            cluster_returns_bps: vec![5.0; 30],
            h0_returns_bps: h0_benign_30,
        },
    ])
    .expect("fail-closed grid");
    assert_eq!(fail_cases[0].verdict, GateVerdict::InsufficientData);
    assert_eq!(fail_cases[1].verdict, GateVerdict::Fail);
    assert!(!fail_cases[2].h0_control_passed);
    assert_eq!(fail_cases[2].verdict, GateVerdict::Fail);
    assert_eq!(fail_cases[3].verdict, GateVerdict::Fail);
    for r in &fail_cases {
        assert!(
            r.mean_bps.is_finite()
                && r.std_bps.is_finite()
                && r.se_hac.is_finite()
                && r.t_hac.is_finite()
                && r.p_value.is_finite()
                && r.sr_per_cluster.is_finite()
                && r.skew.is_finite()
                && r.excess_kurtosis.is_finite()
                && r.dsr_311.is_finite(),
            "zero NaN/Inf permitted in stats report: {:?}",
            r.variant_id
        );
    }
}

#[test]
fn test_qvi_quadratic_inventory_no_instant_churn() {
    let params = QviControllerParams::default();

    // 1. High-vol scenario requested: sigma=50, tau=180, E[alpha]=20, r_inv=0
    // K = 0.0005 * 50^2 * 180 = 225.0 bps; 0.5*K = 112.5 bps.
    // Opening incurs -112.5 bps quadratic step cost => g_long = 20 - 112.5 = -92.5,
    // g_short = -20 - 112.5 = -132.5 => NEVER opens to self-liquidate at next tick.
    let high_vol = QviMarketInput {
        expected_alpha_bps: 20.0,
        half_spread_bps: 1.0,
        l2_impact_bps: 0.5,
        taker_fee_bps: 5.5,
        maker_fee_bps: 2.0,
        sigma_bps: 50.0,
        tau_rem_sec: 180.0,
        inventory_ratio: 0.0,
        rho_t: 0.1,
        drho_dt: -0.05,
    };
    assert!(!matches!(
        decide(&params, &high_vol),
        QviDecision::ImpulsiveTaker { .. }
    ));

    // 2. Moderate-vol entry at r_inv=0 does NOT immediately liquidate at r_inv=1 under identical alpha
    // sigma=10, tau=60 => K = 0.0005 * 100 * 60 = 3.0 bps; c_imp = 0.5 + 5.5 + 0.5 = 6.5 bps.
    // alpha=9.0 => at r_inv=0: g_long = 9.0 - 3.0*0.5 = 7.5 > 6.5 => ImpulsiveTaker(Long, adv=1.0).
    let mod_flat = QviMarketInput {
        expected_alpha_bps: 9.0,
        half_spread_bps: 0.5,
        l2_impact_bps: 0.5,
        taker_fee_bps: 5.5,
        maker_fee_bps: 2.0,
        sigma_bps: 10.0,
        tau_rem_sec: 60.0,
        inventory_ratio: 0.0,
        rho_t: 0.1,
        drho_dt: -0.02,
    };
    match decide(&params, &mod_flat) {
        QviDecision::ImpulsiveTaker {
            direction,
            edge_bps,
            net_advantage_bps,
        } => {
            assert_eq!(direction, Direction::Long);
            assert!((edge_bps - 7.5).abs() < 1e-12);
            assert!((net_advantage_bps - 1.0).abs() < 1e-12);
        }
        other => panic!("expected Long entry at flat state, got {other:?}"),
    }

    // Immediately after entry (r_inv = +1.0) at identical alpha = 9.0:
    // g_long = 9.0 - 3.0*(1.0 + 0.5) = 4.5 < 6.5 (no pyramid)
    // g_short = -9.0 - 3.0*(-1.0 + 0.5) = -7.5 < 6.5 (no instant flip/liquidation)
    let mod_long = QviMarketInput {
        inventory_ratio: 1.0,
        ..mod_flat
    };
    assert!(!matches!(
        decide(&params, &mod_long),
        QviDecision::ImpulsiveTaker { .. }
    ));

    // 3. Verify exact finite-difference asymmetry e*r_inv + 0.5 when r_inv = +1.0:
    // To add Long: penalty = 1.5*K = +4.5 => needs alpha > 6.5 + 4.5 = 11.0.
    // To exit via Short: penalty = -0.5*K = -1.5 => exits when -alpha > 6.5 - 1.5 = 5.0 (alpha < -5.0).
    let add_long_just_above = QviMarketInput {
        expected_alpha_bps: 11.05,
        inventory_ratio: 1.0,
        ..mod_flat
    };
    assert!(matches!(
        decide(&params, &add_long_just_above),
        QviDecision::ImpulsiveTaker {
            direction: Direction::Long,
            ..
        }
    ));
    let exit_short_just_above = QviMarketInput {
        expected_alpha_bps: -5.05,
        inventory_ratio: 1.0,
        ..mod_flat
    };
    match decide(&params, &exit_short_just_above) {
        QviDecision::ImpulsiveTaker {
            direction,
            edge_bps,
            net_advantage_bps,
        } => {
            assert_eq!(direction, Direction::Short);
            assert!((edge_bps - 6.55).abs() < 1e-12);
            assert!((net_advantage_bps - 0.05).abs() < 1e-12);
        }
        other => panic!("expected risk-reducing Short exit, got {other:?}"),
    }
}

#[test]
fn test_hawkes_causal_baseline_normalization_stationary_vs_burst() {
    let params = TimHawkesParams::default();
    let t0_ns: i64 = 1_700_000_000_000_000_000;

    // (a) Stationary flow at 100 trades/s over 360s converges to mu_eff ~ 95..100 s^-1 and rho_t < 0.60
    let mut stationary = HawkesTimState::new(params).expect("init stationary");
    let dt_stat_ns: i64 = 10_000_000; // 10 ms => 100 trades/s
    let n_stat: i64 = 36_000;
    for i in 0..n_stat {
        let ts = t0_ns + i * dt_stat_ns;
        let side = if i % 2 == 0 { Side::Buy } else { Side::Sell };
        stationary
            .on_bybit_trade(ts, side, 1_000.0)
            .expect("stationary trade");
    }
    let mu_eff_stat = stationary.mu_eff();
    assert!(
        (mu_eff_stat - stationary.n_base / BASELINE_TAU_SEC).abs() < 1e-12,
        "mu_eff must equal n_base / BASELINE_TAU_SEC above floor"
    );
    assert!(
        (95.0..=100.5).contains(&mu_eff_stat),
        "expected stationary mu_eff in [95, 100.5], got {mu_eff_stat}"
    );
    assert!(
        stationary.rho_t > 0.40 && stationary.rho_t < 0.60,
        "stationary 100/s flow must not saturate rho_t >= 0.85, got {}",
        stationary.rho_t
    );

    // (b) Sudden burst over stationary baseline:
    // Because 2/3 of TimHawkesParams::default() branching mass sits in the 20s slow kernel,
    // a 10x burst (1000/s) drives rho_t > 0.75 with drho_dt > 0 within 2s, while >= 21.2x (tested at 25x)
    // crosses rho_t >= 0.85 within <= 2s.
    let t_stat_end = t0_ns + (n_stat - 1) * dt_stat_ns;
    let mut burst_10x = stationary.clone();
    let t_burst_start = t_stat_end + dt_stat_ns;
    for k in 0..2_000_i64 {
        let ts = t_burst_start + k * 1_000_000; // 1 ms => 1,000 trades/s (10x)
        let side = if k % 2 == 0 { Side::Buy } else { Side::Sell };
        burst_10x
            .on_bybit_trade(ts, side, 1_000.0)
            .expect("10x burst trade");
    }
    assert!(
        burst_10x.rho_t > 0.75 && burst_10x.drho_dt > 0.0,
        "10x burst over 2s must strongly elevate rho_t (>0.75) with drho_dt > 0, got rho_t={}, drho_dt={}",
        burst_10x.rho_t,
        burst_10x.drho_dt
    );

    let mut burst_25x = stationary;
    let mut cross_dt_ns: Option<i64> = None;
    for k in 0..5_000_i64 {
        let ts = t_burst_start + k * 400_000; // 0.4 ms => 2,500 trades/s (25x)
        let side = if k % 2 == 0 { Side::Buy } else { Side::Sell };
        burst_25x
            .on_bybit_trade(ts, side, 1_000.0)
            .expect("25x burst trade");
        if cross_dt_ns.is_none() && burst_25x.rho_t >= 0.85 && burst_25x.drho_dt > 0.0 {
            cross_dt_ns = Some(ts - t_stat_end);
        }
    }
    let crossed_in_ns = cross_dt_ns.expect("25x burst must cross rho_t >= 0.85 within 2s");
    assert!(
        crossed_in_ns <= 2_000_000_000,
        "expected crossing within <= 2s, took {} ns",
        crossed_in_ns
    );
    assert!(
        burst_25x.rho_t >= 0.85 && burst_25x.drho_dt > 0.0,
        "25x burst at 2s must sustain rho_t >= 0.85 and drho_dt > 0, got rho_t={}, drho_dt={}",
        burst_25x.rho_t,
        burst_25x.drho_dt
    );

    // (c) Low-rate regime (3 trades in 1s) preserves exact mu_eff == 1.0 s^-1 floor
    let mut low = HawkesTimState::new(params).expect("init low");
    low.on_bybit_trade(t0_ns, Side::Buy, 10_000.0)
        .expect("low 1");
    low.on_bybit_trade(t0_ns + 500_000_000, Side::Sell, 10_000.0)
        .expect("low 2");
    low.on_bybit_trade(t0_ns + 1_000_000_000, Side::Buy, 10_000.0)
        .expect("low 3");
    assert!(low.n_base < BASELINE_TAU_SEC);
    assert!((low.mu_eff() - 1.0).abs() < 1e-15);
    assert!((low.lambda_pos - (params.mu_pos + low.r_pos)).abs() < 1e-12);
    assert!((low.lambda_neg - (params.mu_neg + low.r_neg)).abs() < 1e-12);
}

use crate::application::wire_exec::ExecutedWireFill;
use crate::domain::stats::*;
use crate::domain::{error::QviError, fees::*, ledger::FillRecord, types::*};
use crate::domain::{qvi_controller::QviControllerParams, tim_hawkes::TimHawkesParams};
use serde::{Deserialize, Serialize};

/// Execution latency/fee regime identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionProfileId {
    Vip0Rtt50ms,
    Vip0Rtt5ms,
    Vip0Rtt250ms,
    DiagZero,
}

/// Execution profile defining causal RTT latency, maker/taker fees, and binding gate status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ExecutionProfile {
    pub id: ExecutionProfileId,
    pub name: &'static str,
    pub rtt_ms: u64,
    pub maker_fee_e8: RateE8,
    pub taker_fee_e8: RateE8,
    pub is_binding: bool,
}

const fn ep(id: ExecutionProfileId, n: &'static str, r: u64, v: bool) -> ExecutionProfile {
    let (m, t, z) = (VIP0_MAKER_FEE_E8, VIP0_TAKER_FEE_E8, ZERO_FEE_E8);
    ExecutionProfile {
        id,
        name: n,
        rtt_ms: r,
        maker_fee_e8: if v { m } else { z },
        taker_fee_e8: if v { t } else { z },
        is_binding: r == 50,
    }
}

impl ExecutionProfile {
    /// Returns the 4 canonical execution profiles; only `Vip0Rtt50ms` is binding.
    pub const fn all_profiles() -> [ExecutionProfile; 4] {
        use ExecutionProfileId::*;
        [
            ep(Vip0Rtt50ms, "vip0_rtt50ms", 50, true),
            ep(Vip0Rtt5ms, "vip0_rtt5ms", 5, true),
            ep(Vip0Rtt250ms, "vip0_rtt250ms", 250, true),
            ep(DiagZero, "diag_zero", 0, false),
        ]
    }
}

/// Strategy hypothesis family around funding settlement `T_settle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrategyFamily {
    S1PostSettleTimRebound,
    S2PostSettleMomentumSweep,
    S3PreSettleFundingHarvest,
}

/// Strategy horizon specification in the 9-variant falsification grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct StrategyVariant {
    pub id: &'static str,
    pub family: StrategyFamily,
    pub window_sec: i64,
}

const fn sv(id: &'static str, family: StrategyFamily, window_sec: i64) -> StrategyVariant {
    StrategyVariant {
        id,
        family,
        window_sec,
    }
}

impl StrategyVariant {
    /// Returns the exact 9-variant falsification grid (S1 30/90/180, S2 5/15/60, S3 10/60/180).
    pub const fn all_grid_9() -> [StrategyVariant; 9] {
        use StrategyFamily::*;
        [
            sv("S1_30s", S1PostSettleTimRebound, 30),
            sv("S1_90s", S1PostSettleTimRebound, 90),
            sv("S1_180s", S1PostSettleTimRebound, 180),
            sv("S2_5s", S2PostSettleMomentumSweep, 5),
            sv("S2_15s", S2PostSettleMomentumSweep, 15),
            sv("S2_60s", S2PostSettleMomentumSweep, 60),
            sv("S3_10s", S3PreSettleFundingHarvest, 10),
            sv("S3_60s", S3PreSettleFundingHarvest, 60),
            sv("S3_180s", S3PreSettleFundingHarvest, 180),
        ]
    }

    /// Computes `(expected_alpha_bps, required_dir, start_ns, end_ns, is_s3)` for `t_settle_ns`.
    pub fn eval_ctx(
        self,
        t0: i64,
        em: f64,
        it: f64,
        fr_pred: Option<RateE8>,
        fr_settled: Option<RateE8>,
    ) -> (f64, Option<Direction>, i64, i64, bool) {
        use StrategyFamily::*;
        let w = self.window_sec.saturating_mul(1_000_000_000);
        match self.family {
            S1PostSettleTimRebound => (
                -em,
                fr_settled.and_then(|f| Direction::from_sign(-f.0)),
                t0,
                t0 + w,
                false,
            ),
            S2PostSettleMomentumSweep => (
                it,
                fr_settled.and_then(|f| Direction::from_sign(f.0)),
                t0,
                t0 + w,
                false,
            ),
            S3PreSettleFundingHarvest => (
                fr_pred.map_or(0.0, |f| -f.to_bps_f64()),
                fr_pred.and_then(|f| Direction::from_sign(-f.0)),
                t0 - w,
                t0,
                true,
            ),
        }
    }
}

/// Global simulation configuration for episode and directory scans.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimConfig {
    pub initial_cash_e8: NotionalE8,
    pub order_notional_e8: NotionalE8,
    pub fr_gate_bps: f64,
    pub tim_params: TimHawkesParams,
    pub qvi_params: QviControllerParams,
    pub verify_sha256: bool,
}

impl Default for SimConfig {
    fn default() -> Self {
        Self {
            initial_cash_e8: NotionalE8(100_000 * SCALE_E8),
            order_notional_e8: NotionalE8(1_000 * SCALE_E8),
            fr_gate_bps: 12.0,
            tim_params: TimHawkesParams::default(),
            qvi_params: QviControllerParams::default(),
            verify_sha256: true,
        }
    }
}

/// Optional causal controller trace captured on order submissions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionTrace {
    pub symbol: String,
    pub profile_id: ExecutionProfileId,
    pub variant_id: String,
    pub ts_ns: i64,
    pub action: String,
    pub edge_bps: f64,
    pub net_advantage_bps: f64,
}

/// Optional fill trace captured when `capture_traces == true`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FillTrace {
    pub symbol: String,
    pub profile_id: ExecutionProfileId,
    pub variant_id: String,
    pub is_control: bool,
    pub submit_ns: i64,
    pub release_ns: i64,
    pub exec_ns: i64,
    pub exec_exch_ns: i64,
    pub reason: String,
    #[serde(flatten)]
    pub fill: FillRecord,
}

impl FillTrace {
    /// Builds a `FillTrace` from an executed wire fill and slot metadata.
    pub fn from_exec(m: (&str, bool), s: (ExecutionProfileId, &str), x: ExecutedWireFill) -> Self {
        Self {
            symbol: m.0.into(),
            profile_id: s.0,
            variant_id: s.1.into(),
            is_control: m.1,
            submit_ns: x.submit_ns,
            release_ns: x.release_ns,
            exec_ns: x.exec_ns,
            exec_exch_ns: x.exec_exch_ns,
            reason: x.reason.as_str().into(),
            fill: x.fill,
        }
    }
}

/// Equal-weighted cluster return summary for one `(profile, variant)` slot in an episode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlotClusterMetrics {
    pub profile_id: ExecutionProfileId,
    pub variant_id: String,
    pub treatment_mean_bps: Option<f64>,
    pub control_mean_bps: Option<f64>,
    pub max_abs_drift_e8: i128,
    pub fill_count: u64,
}

/// Episode-level cluster report aggregating all 36 `(profile, variant)` slots.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EpisodeClusterReport {
    pub episode_id: String,
    pub cluster_hour_utc: String,
    pub t_settle_ms: i64,
    pub events_read: u64,
    pub valid_treatment_symbols: usize,
    pub valid_control_symbols: usize,
    pub invalidated_symbols: usize,
    pub max_abs_drift_e8: i128,
    pub slots: Vec<SlotClusterMetrics>,
}

/// Statistical falsification report for one execution profile across the 9 strategy variants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileGridReport {
    pub profile_id: ExecutionProfileId,
    pub profile_name: String,
    pub rtt_ms: u64,
    pub is_binding: bool,
    pub max_abs_drift_e8: i128,
    pub variants: Vec<VariantStatsReport>,
}

/// Multi-episode falsification scan summary across all profiles and clusters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScanReport {
    pub episode_count: usize,
    pub valid_treatment_clusters: usize,
    pub valid_control_clusters: usize,
    pub global_max_abs_drift_e8: i128,
    pub binding_any_pass: bool,
    pub episodes: Vec<EpisodeClusterReport>,
    pub profiles: Vec<ProfileGridReport>,
    pub decision_traces: Vec<DecisionTrace>,
    pub fill_traces: Vec<FillTrace>,
}

/// Aggregates chronological episodes across all 4 profiles using `evaluate_profile_grid`.
pub fn build_scan_report(
    eps: Vec<EpisodeClusterReport>,
    decs: Vec<DecisionTrace>,
    fills: Vec<FillTrace>,
) -> Result<ScanReport, QviError> {
    let (mut profiles, mut gd, mut pass) = (Vec::with_capacity(4), 0_i128, false);
    for (pi, p) in ExecutionProfile::all_profiles().iter().enumerate() {
        let (mut pd, mut inputs) = (0_i128, Vec::with_capacity(9));
        for (vi, v) in StrategyVariant::all_grid_9().iter().enumerate() {
            let (k, mut vd, mut tr, mut h0) = (pi * 9 + vi, 0_i128, vec![], vec![]);
            for e in &eps {
                let s = &e.slots[k];
                vd = vd.max(s.max_abs_drift_e8);
                tr.extend(s.treatment_mean_bps);
                h0.extend(s.control_mean_bps);
            }
            pd = pd.max(vd);
            inputs.push(VariantEvalInput {
                variant_id: v.id.into(),
                is_binding: p.is_binding,
                max_abs_drift_e8: vd,
                cluster_returns_bps: tr,
                h0_returns_bps: h0,
            });
        }
        gd = gd.max(pd);
        let variants = evaluate_profile_grid(&inputs)?;
        pass |= p.is_binding && variants.iter().any(|v| v.verdict == GateVerdict::Pass);
        profiles.push(ProfileGridReport {
            profile_id: p.id,
            profile_name: p.name.into(),
            rtt_ms: p.rtt_ms,
            is_binding: p.is_binding,
            max_abs_drift_e8: pd,
            variants,
        });
    }
    Ok(ScanReport {
        episode_count: eps.len(),
        valid_treatment_clusters: eps.iter().filter(|e| e.valid_treatment_symbols > 0).count(),
        valid_control_clusters: eps.iter().filter(|e| e.valid_control_symbols > 0).count(),
        global_max_abs_drift_e8: gd,
        binding_any_pass: pass,
        episodes: eps,
        profiles,
        decision_traces: decs,
        fill_traces: fills,
    })
}

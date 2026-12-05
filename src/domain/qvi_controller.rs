use serde::{Deserialize, Serialize};

use crate::domain::types::Direction;

/// Policy parameters governing the HJB-QVI impulse, passive quoting, and cancel regions.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct QviControllerParams {
    pub gamma_risk: f64,
    pub adverse_sel_k: f64,
    pub adverse_sel_drift_k: f64,
    pub rho_crit_cancel: f64,
    pub min_passive_spread_bps: f64,
}

impl Default for QviControllerParams {
    fn default() -> Self {
        Self {
            gamma_risk: 0.0005,
            adverse_sel_k: 1.5,
            adverse_sel_drift_k: 0.5,
            rho_crit_cancel: 0.85,
            min_passive_spread_bps: 0.25,
        }
    }
}

/// Instantaneous market and state snapshot consumed by the QVI controller.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QviMarketInput {
    pub expected_alpha_bps: f64,
    pub half_spread_bps: f64,
    pub l2_impact_bps: f64,
    pub taker_fee_bps: f64,
    pub maker_fee_bps: f64,
    pub sigma_bps: f64,
    pub tau_rem_sec: f64,
    pub inventory_ratio: f64,
    pub rho_t: f64,
    pub drho_dt: f64,
}

/// Reason why passive quoting is withdrawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CancelReason {
    CriticalHawkesRegime,
    AdverseSelectionDominates,
    InvalidMarketInput,
}

/// Optimal QVI control decision across impulse, continuation, and cancel regions.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum QviDecision {
    ImpulsiveTaker {
        direction: Direction,
        edge_bps: f64,
        net_advantage_bps: f64,
    },
    PassiveQuote {
        bid_skew_bps: f64,
        ask_skew_bps: f64,
        adverse_selection_bps: f64,
    },
    Cancel {
        reason: CancelReason,
    },
}

fn inputs_valid(params: &QviControllerParams, input: &QviMarketInput) -> bool {
    let non_neg_params = [
        params.gamma_risk,
        params.adverse_sel_k,
        params.adverse_sel_drift_k,
        params.rho_crit_cancel,
        params.min_passive_spread_bps,
    ];
    let non_neg_inputs = [
        input.half_spread_bps,
        input.l2_impact_bps,
        input.taker_fee_bps,
        input.maker_fee_bps,
        input.sigma_bps,
        input.tau_rem_sec,
        input.rho_t,
    ];
    let signed_inputs = [
        input.expected_alpha_bps,
        input.inventory_ratio,
        input.drho_dt,
    ];
    non_neg_params.iter().all(|v| v.is_finite() && *v >= 0.0)
        && non_neg_inputs.iter().all(|v| v.is_finite() && *v >= 0.0)
        && signed_inputs.iter().all(|v| v.is_finite())
}

fn is_reducing(inventory_ratio: f64, dir: Direction) -> bool {
    inventory_ratio.abs() > 1e-12 && (inventory_ratio * dir.sign_f64()) < 0.0
}

fn hawkes_allows(
    params: &QviControllerParams,
    input: &QviMarketInput,
    dir: Direction,
    require_decel_on_open: bool,
) -> bool {
    if is_reducing(input.inventory_ratio, dir) {
        return true;
    }
    if require_decel_on_open {
        input.rho_t < params.rho_crit_cancel && input.drho_dt < 0.0
    } else {
        true
    }
}

/// Evaluates the deterministic HJB-QVI boundary with optional Hawkes deceleration gate on opens.
pub fn decide_with_hawkes_gate(
    params: &QviControllerParams,
    input: &QviMarketInput,
    require_decel_on_open: bool,
) -> QviDecision {
    if !inputs_valid(params, input) {
        return QviDecision::Cancel {
            reason: CancelReason::InvalidMarketInput,
        };
    }
    let quad_k = params.gamma_risk * input.sigma_bps * input.sigma_bps * input.tau_rem_sec;
    let g_long = input.expected_alpha_bps - quad_k * (input.inventory_ratio + 0.5);
    let g_short = -input.expected_alpha_bps - quad_k * (-input.inventory_ratio + 0.5);
    let impulse_cost = input.half_spread_bps + input.taker_fee_bps + input.l2_impact_bps;
    let g_cont = input.expected_alpha_bps - quad_k * input.inventory_ratio;
    if ![quad_k, g_long, g_short, impulse_cost, g_cont]
        .iter()
        .all(|v| v.is_finite())
    {
        return QviDecision::Cancel {
            reason: CancelReason::InvalidMarketInput,
        };
    }

    let mut cands = [
        (Direction::Long, g_long, g_long - impulse_cost),
        (Direction::Short, g_short, g_short - impulse_cost),
    ];
    if cands[1].2 > cands[0].2 {
        cands.swap(0, 1);
    }
    for (dir, edge_bps, net_adv) in cands {
        if net_adv > 0.0 && hawkes_allows(params, input, dir, require_decel_on_open) {
            return QviDecision::ImpulsiveTaker {
                direction: dir,
                edge_bps,
                net_advantage_bps: net_adv,
            };
        }
    }

    if input.rho_t >= params.rho_crit_cancel {
        return QviDecision::Cancel {
            reason: CancelReason::CriticalHawkesRegime,
        };
    }

    let as_cost = params.adverse_sel_k * input.rho_t
        + params.adverse_sel_drift_k * input.drho_dt.max(0.0)
        + 0.5 * input.expected_alpha_bps.abs();
    let passive_capture = input.half_spread_bps - input.maker_fee_bps;
    if !as_cost.is_finite() || as_cost >= passive_capture - params.min_passive_spread_bps {
        return QviDecision::Cancel {
            reason: CancelReason::AdverseSelectionDominates,
        };
    }

    QviDecision::PassiveQuote {
        bid_skew_bps: (input.half_spread_bps - g_cont).max(0.0),
        ask_skew_bps: (input.half_spread_bps + g_cont).max(0.0),
        adverse_selection_bps: as_cost,
    }
}

/// Evaluates the deterministic HJB-QVI boundary to select taker impulse, passive skew, or cancel.
pub fn decide(params: &QviControllerParams, input: &QviMarketInput) -> QviDecision {
    decide_with_hawkes_gate(params, input, false)
}

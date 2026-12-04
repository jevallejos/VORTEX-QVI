use std::f64::consts::E;

use serde::{Deserialize, Serialize};

use crate::domain::error::QviError;
use crate::domain::normal_dist::{normal_cdf, normal_inv_cdf};

pub const M_PRIOR: usize = 302;
pub const M_GRID: usize = 9;
pub const M_CUM: usize = 311;
pub const ALPHA_FWER: f64 = 0.01;
pub const MIN_CLUSTERS_FOR_PASS: usize = 20;
pub const DSR_PASS_THRESHOLD: f64 = 0.95;

const EULER_GAMMA: f64 = 0.5772156649015329;

/// Final statistical falsification verdict for a variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GateVerdict {
    Pass,
    Fail,
    InsufficientData,
    DiagnosticOnly,
}

/// Output of Newey-West Bartlett HAC estimation and cluster return moments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct NeweyWestResult {
    pub n: usize,
    pub lag: usize,
    pub mean_bps: f64,
    pub median_bps: f64,
    pub std_bps: f64,
    pub se_hac: f64,
    pub t_hac: f64,
    pub p_value: f64,
    pub sr_per_cluster: f64,
    pub skew: f64,
    pub excess_kurtosis: f64,
}

/// Per-variant return series and binding flags fed into `evaluate_profile_grid`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VariantEvalInput {
    pub variant_id: String,
    pub is_binding: bool,
    pub max_abs_drift_e8: i128,
    pub cluster_returns_bps: Vec<f64>,
    pub h0_returns_bps: Vec<f64>,
}

/// Complete falsification statistics report for one profile variant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VariantStatsReport {
    pub variant_id: String,
    pub is_binding: bool,
    pub max_abs_drift_e8: i128,
    pub n_clusters: usize,
    pub bartlett_lag: usize,
    pub mean_bps: f64,
    pub median_bps: f64,
    pub std_bps: f64,
    pub se_hac: f64,
    pub t_hac: f64,
    pub p_value: f64,
    pub sr_per_cluster: f64,
    pub skew: f64,
    pub excess_kurtosis: f64,
    pub h1_mean_bps: f64,
    pub h1_t_hac: f64,
    pub h2_mean_bps: f64,
    pub h2_t_hac: f64,
    pub h0_mean_bps: f64,
    pub h0_t_hac: f64,
    pub h0_control_passed: bool,
    pub holm_rank: usize,
    pub t_crit_holm: f64,
    pub holm_passed: bool,
    pub dsr_311: f64,
    pub n_min_311: u64,
    pub verdict: GateVerdict,
}

/// Computes the two-sided normal critical z-threshold for `m_eff` hypotheses at FWER `alpha_fwer`.
pub fn t_crit_for_m(m_eff: usize, alpha_fwer: f64) -> Result<f64, QviError> {
    if m_eff == 0 {
        return Err(QviError::InvalidMathInput("m_eff must be >= 1".into()));
    }
    if !alpha_fwer.is_finite() || alpha_fwer <= 0.0 || alpha_fwer >= 1.0 {
        return Err(QviError::InvalidProbability(alpha_fwer));
    }
    normal_inv_cdf(1.0 - alpha_fwer / (2.0 * m_eff as f64))
}

fn nw_base(n: usize, mean_bps: f64, median_bps: f64) -> NeweyWestResult {
    let mut r = NeweyWestResult::default();
    (r.n, r.mean_bps, r.median_bps, r.p_value) = (n, mean_bps, median_bps, 1.0);
    r
}

fn sr_var_factor(sr: f64, skew: f64, excess_kurtosis: f64) -> f64 {
    1.0 - skew * sr + 0.25 * (excess_kurtosis + 2.0) * sr * sr
}

/// Computes Newey-West Bartlett HAC standard errors, t-statistic, and sample moments.
pub fn newey_west_hac(returns: &[f64]) -> Result<NeweyWestResult, QviError> {
    let n = returns.len();
    if n < 2 || returns.iter().any(|v| !v.is_finite()) {
        return Err(QviError::InvalidMathInput("invalid returns slice".into()));
    }
    let n_f = n as f64;
    let mean_bps = returns.iter().sum::<f64>() / n_f;
    let mut sorted = returns.to_vec();
    sorted.sort_by(f64::total_cmp);
    let median_bps = 0.5 * (sorted[(n - 1) / 2] + sorted[n / 2]);
    let mut res = nw_base(n, mean_bps, median_bps);
    let e: Vec<f64> = returns.iter().map(|&x| x - mean_bps).collect();
    let m2: f64 = e.iter().map(|v| v * v).sum();
    let std_bps = (m2 / (n_f - 1.0)).sqrt();
    if std_bps.is_finite() && std_bps > 1e-12 {
        let pop_var = m2 / n_f;
        let lag = ((4.0 * (n_f / 100.0).powf(2.0 / 9.0)).floor() as usize).min(n - 1);
        res.lag = lag;
        res.std_bps = std_bps;
        res.sr_per_cluster = mean_bps / std_bps;
        let v = pop_var;
        res.skew = (e.iter().map(|x| x.powi(3)).sum::<f64>() / n_f) / v.powf(1.5);
        res.excess_kurtosis = (e.iter().map(|x| x.powi(4)).sum::<f64>() / n_f) / (v * v) - 3.0;
        let mut lrv = pop_var;
        for l in 1..=lag {
            let w = 1.0 - (l as f64) / ((lag + 1) as f64);
            lrv += 2.0 * w * ((l..n).map(|t| e[t] * e[t - l]).sum::<f64>() / n_f);
        }
        if lrv.is_finite() && lrv > 1e-18 {
            res.se_hac = (lrv / n_f).sqrt();
            res.t_hac = mean_bps / res.se_hac;
            res.p_value = (2.0 * normal_cdf(-res.t_hac.abs())).clamp(0.0, 1.0);
        }
    }
    Ok(res)
}

/// Computes the Bailey-Lopez de Prado Deflated Sharpe Ratio across `m_cum` hypotheses.
pub fn deflated_sharpe_311(
    sr: f64,
    n: usize,
    skew: f64,
    excess_kurtosis: f64,
    cross_sr_std: f64,
    m_cum: usize,
) -> Result<f64, QviError> {
    if m_cum == 0 || !cross_sr_std.is_finite() || cross_sr_std < 0.0 {
        return Err(QviError::InvalidMathInput("invalid DSR parameters".into()));
    }
    let rad = sr_var_factor(sr, skew, excess_kurtosis);
    if n < 2 || !sr.is_finite() || sr <= 0.0 || !rad.is_finite() || rad <= 1e-24 {
        return Ok(0.0);
    }
    let sr0 = if m_cum <= 1 || cross_sr_std == 0.0 {
        0.0
    } else {
        let m_f = m_cum as f64;
        let z1 = normal_inv_cdf(1.0 - 1.0 / m_f)?;
        let z2 = normal_inv_cdf(1.0 - 1.0 / (m_f * E))?;
        cross_sr_std * ((1.0 - EULER_GAMMA) * z1 + EULER_GAMMA * z2)
    };
    Ok(normal_cdf((sr - sr0) * ((n - 1) as f64).sqrt() / rad.sqrt()).clamp(0.0, 1.0))
}

/// Minimum cluster count required for observed `sr` to reach `t_crit` under non-normal moments.
pub fn n_min_311(sr: f64, skew: f64, excess_kurtosis: f64, t_crit: f64) -> u64 {
    let b = sr_var_factor(sr, skew, excess_kurtosis);
    let fin = sr.is_finite() && t_crit.is_finite() && b.is_finite();
    if !(fin && sr > 1e-12 && t_crit > 0.0 && b > 0.0) {
        return u64::MAX;
    }
    let raw = 1.0 + b * (t_crit / sr).powi(2);
    if raw < u64::MAX as f64 {
        raw.ceil() as u64
    } else {
        u64::MAX
    }
}

fn sum_slice(returns: &[f64]) -> Result<NeweyWestResult, QviError> {
    if returns.len() >= 2 {
        return newey_west_hac(returns);
    }
    if returns.iter().any(|v| !v.is_finite()) {
        return Err(QviError::InvalidMathInput("non-finite return".into()));
    }
    let val = returns.first().copied().unwrap_or(0.0);
    Ok(nw_base(returns.len(), val, val))
}

/// Evaluates the full profile grid with HAC, split-half, H0 control, Holm-311, and DSR-311 gates.
pub fn evaluate_profile_grid(
    inputs: &[VariantEvalInput],
) -> Result<Vec<VariantStatsReport>, QviError> {
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    let mut rows = Vec::with_capacity(inputs.len());
    for it in inputs {
        let (c, h0) = (&it.cluster_returns_bps, &it.h0_returns_bps);
        let (a, b) = c.split_at(c.len() / 2);
        let row = (sum_slice(c)?, sum_slice(a)?, sum_slice(b)?, sum_slice(h0)?);
        rows.push(row);
    }
    let srs: Vec<f64> = rows
        .iter()
        .filter(|r| r.0.n >= 2)
        .map(|r| r.0.sr_per_cluster)
        .collect();
    let cross_sr_std = if srs.len() < 2 {
        0.0
    } else {
        let k = srs.len() as f64;
        let m = srs.iter().sum::<f64>() / k;
        (srs.iter().map(|v| (v - m) * (v - m)).sum::<f64>() / (k - 1.0)).sqrt()
    };
    let t_crit_base = t_crit_for_m(M_CUM, ALPHA_FWER)?;
    let mut order: Vec<usize> = (0..inputs.len()).collect();
    let pv = |i: usize| rows[i].0.p_value;
    order.sort_by(|&a, &b| pv(a).total_cmp(&pv(b)).then(a.cmp(&b)));
    let mut holm = vec![(0usize, t_crit_base, false); inputs.len()];
    let mut active = true;
    for (k, &idx) in order.iter().enumerate() {
        let m_eff = M_CUM.saturating_sub(k).max(1);
        let t_k = t_crit_for_m(m_eff, ALPHA_FWER)?;
        let pass =
            active && rows[idx].0.t_hac.abs() >= t_k && pv(idx) <= ALPHA_FWER / (m_eff as f64);
        active = pass;
        holm[idx] = (k, t_k, pass);
    }
    let mut reports = Vec::with_capacity(inputs.len());
    for (i, item) in inputs.iter().enumerate() {
        let (st, h1, h2, h0) = rows[i];
        let (sr, sk, ex) = (st.sr_per_cluster, st.skew, st.excess_kurtosis);
        let h0_ok = !item.h0_returns_bps.is_empty() && h0.t_hac < 2.0 && st.mean_bps > h0.mean_bps;
        let dsr_311 = deflated_sharpe_311(sr, st.n, sk, ex, cross_sr_std, M_CUM)?;
        let n_min = n_min_311(sr, sk, ex, t_crit_base);
        let pos = [st.mean_bps, st.median_bps, h1.mean_bps, h2.mean_bps]
            .iter()
            .all(|v| *v > 0.0);
        let ok = holm[i].2 && h0_ok && dsr_311 >= DSR_PASS_THRESHOLD && pos;
        let verdict = match (item.is_binding, item.max_abs_drift_e8, st.n, ok) {
            (false, _, _, _) => GateVerdict::DiagnosticOnly,
            (true, d, _, _) if d != 0 => GateVerdict::Fail,
            (true, 0, n, _) if n < MIN_CLUSTERS_FOR_PASS => GateVerdict::InsufficientData,
            (true, 0, _, true) => GateVerdict::Pass,
            _ => GateVerdict::Fail,
        };
        reports.push(VariantStatsReport {
            variant_id: item.variant_id.clone(),
            is_binding: item.is_binding,
            max_abs_drift_e8: item.max_abs_drift_e8,
            n_clusters: st.n,
            bartlett_lag: st.lag,
            mean_bps: st.mean_bps,
            median_bps: st.median_bps,
            std_bps: st.std_bps,
            se_hac: st.se_hac,
            t_hac: st.t_hac,
            p_value: st.p_value,
            sr_per_cluster: sr,
            skew: sk,
            excess_kurtosis: ex,
            h1_mean_bps: h1.mean_bps,
            h1_t_hac: h1.t_hac,
            h2_mean_bps: h2.mean_bps,
            h2_t_hac: h2.t_hac,
            h0_mean_bps: h0.mean_bps,
            h0_t_hac: h0.t_hac,
            h0_control_passed: h0_ok,
            holm_rank: holm[i].0,
            t_crit_holm: holm[i].1,
            holm_passed: holm[i].2,
            dsr_311,
            n_min_311: n_min,
            verdict,
        });
    }
    Ok(reports)
}

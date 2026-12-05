use serde::{Deserialize, Serialize};

use crate::domain::error::QviError;
use crate::domain::types::Side;

/// Parameters for the bivariate Hawkes process, transient impact model (TIM), and Binance lead.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TimHawkesParams {
    pub mu_pos: f64,
    pub mu_neg: f64,
    pub alpha_self_fast: f64,
    pub alpha_self_slow: f64,
    pub alpha_cross_fast: f64,
    pub alpha_cross_slow: f64,
    pub beta_fast: f64,
    pub beta_slow: f64,
    pub tim_c_fast: f64,
    pub tim_c_slow: f64,
    pub tim_kappa_fast: f64,
    pub tim_kappa_slow: f64,
    pub v_ref_usd: f64,
    pub lead_c: f64,
    pub lead_kappa: f64,
    pub beta_lead: f64,
}

impl Default for TimHawkesParams {
    fn default() -> Self {
        Self {
            mu_pos: 0.5,
            mu_neg: 0.5,
            alpha_self_fast: 0.25,
            alpha_self_slow: 0.02,
            alpha_cross_fast: 0.05,
            alpha_cross_slow: 0.01,
            beta_fast: 1.0,
            beta_slow: 0.05,
            tim_c_fast: 1.8,
            tim_c_slow: 0.9,
            tim_kappa_fast: 0.4,
            tim_kappa_slow: 0.02,
            v_ref_usd: 10_000.0,
            lead_c: 1.2,
            lead_kappa: 0.01,
            beta_lead: 0.5,
        }
    }
}

fn is_pos(v: f64) -> bool {
    v.is_finite() && v > 0.0
}

fn check_notional(v: f64) -> Result<(), QviError> {
    if is_pos(v) {
        Ok(())
    } else {
        Err(QviError::InvalidMathInput(format!("invalid notional: {v}")))
    }
}

fn pos4(a: f64, b: f64, c: f64, d: f64) -> bool {
    is_pos(a) && is_pos(b) && is_pos(c) && is_pos(d)
}

fn nn4(a: f64, b: f64, c: f64, d: f64) -> bool {
    [a, b, c, d].iter().all(|v| v.is_finite() && *v >= 0.0)
}

fn fin4(a: f64, b: f64, c: f64, d: f64) -> bool {
    a.is_finite() && b.is_finite() && c.is_finite() && d.is_finite()
}

impl TimHawkesParams {
    /// Validates positivity, non-negativity, and finiteness of all model parameters.
    pub fn validate(&self) -> Result<(), QviError> {
        let p = self;
        let pos_ok = pos4(p.mu_pos, p.mu_neg, p.beta_fast, p.beta_slow)
            && pos4(
                p.tim_kappa_fast,
                p.tim_kappa_slow,
                p.v_ref_usd,
                p.lead_kappa,
            );
        let nn_ok = nn4(
            p.alpha_self_fast,
            p.alpha_self_slow,
            p.alpha_cross_fast,
            p.alpha_cross_slow,
        ) && nn4(p.tim_c_fast, p.tim_c_slow, p.lead_c, 0.0);
        if pos_ok && nn_ok && p.beta_lead.is_finite() {
            Ok(())
        } else {
            Err(QviError::InvalidMathInput("invalid TimHawkesParams".into()))
        }
    }
}

const RHO_EMA_TAU_SEC: f64 = 0.5;
/// Slow causal exponential baseline decay time constant (seconds) for `n_base`.
pub const BASELINE_TAU_SEC: f64 = 120.0;

/// Causal continuous-time state for bivariate Hawkes intensity, TIM, and lead-lag impact.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HawkesTimState {
    pub params: TimHawkesParams,
    pub last_ts_ns: Option<i64>,
    pub n_base: f64,
    pub r_pos_fast: f64,
    pub r_pos_slow: f64,
    pub r_neg_fast: f64,
    pub r_neg_slow: f64,
    pub r_pos: f64,
    pub r_neg: f64,
    pub lambda_pos: f64,
    pub lambda_neg: f64,
    pub rho_t: f64,
    pub rho_ema: f64,
    pub drho_dt: f64,
    pub i_fast: f64,
    pub i_slow: f64,
    pub i_trans: f64,
    pub i_perm_lead: f64,
    pub e_mech: f64,
}

impl HawkesTimState {
    /// Creates an initialized state after validating `params`.
    pub fn new(params: TimHawkesParams) -> Result<Self, QviError> {
        params.validate()?;
        Ok(Self {
            lambda_pos: params.mu_pos,
            lambda_neg: params.mu_neg,
            params,
            ..Self::default()
        })
    }

    /// Returns the causal effective baseline intensity `mu_eff` in s^-1.
    pub fn mu_eff(&self) -> f64 {
        let mu_floor = self.params.mu_pos + self.params.mu_neg;
        mu_floor.max(self.n_base / BASELINE_TAU_SEC)
    }

    /// Advances state causally to `ts_ns`, decaying intensities and impacts, returning `dt_sec`.
    pub fn advance_time(&mut self, ts_ns: i64) -> Result<f64, QviError> {
        let Some(prev_ns) = self.last_ts_ns else {
            self.last_ts_ns = Some(ts_ns);
            self.recompute_derived();
            self.rho_ema = self.rho_t;
            self.drho_dt = 0.0;
            return Ok(0.0);
        };
        if ts_ns < prev_ns {
            return Err(QviError::NonMonotonicTimestamp {
                prev_ns,
                got_ns: ts_ns,
            });
        }
        let dt_sec = ((i128::from(ts_ns) - i128::from(prev_ns)) as f64) / 1e9;
        let prev_rho = self.rho_t;
        if dt_sec > 0.0 {
            let p = &self.params;
            self.n_base *= (-dt_sec / BASELINE_TAU_SEC).exp();
            let (ef, es) = ((-p.beta_fast * dt_sec).exp(), (-p.beta_slow * dt_sec).exp());
            (self.r_pos_fast, self.r_neg_fast) = (self.r_pos_fast * ef, self.r_neg_fast * ef);
            (self.r_pos_slow, self.r_neg_slow) = (self.r_pos_slow * es, self.r_neg_slow * es);
            self.i_fast *= (-p.tim_kappa_fast * dt_sec).exp();
            self.i_slow *= (-p.tim_kappa_slow * dt_sec).exp();
            self.i_perm_lead *= (-p.lead_kappa * dt_sec).exp();
        }
        self.last_ts_ns = Some(ts_ns);
        self.recompute_derived();
        self.update_rho_ema(prev_rho, dt_sec);
        self.check_finite()?;
        Ok(dt_sec)
    }

    /// Updates Hawkes excitation and Bybit transient impact upon an aggressive Bybit trade.
    pub fn on_bybit_trade(
        &mut self,
        ts_ns: i64,
        side: Side,
        notional_usd: f64,
    ) -> Result<(), QviError> {
        check_notional(notional_usd)?;
        self.advance_time(ts_ns)?;
        self.n_base += 1.0;
        let buy = if matches!(side, Side::Buy) { 1.0 } else { 0.0 };
        self.r_pos_fast += buy;
        self.r_pos_slow += buy;
        self.r_neg_fast += 1.0 - buy;
        self.r_neg_slow += 1.0 - buy;
        let mag = (notional_usd / self.params.v_ref_usd).sqrt();
        let eps = side.sign_f64();
        self.i_fast += eps * mag * self.params.tim_c_fast;
        self.i_slow += eps * mag * self.params.tim_c_slow;
        self.recompute_derived();
        self.drho_dt = (self.rho_t - self.rho_ema) / RHO_EMA_TAU_SEC;
        self.check_finite()
    }

    /// Updates permanent cross-venue lead-lag impact upon a Binance aggressive trade.
    pub fn on_binance_trade(
        &mut self,
        ts_ns: i64,
        side: Side,
        notional_usd: f64,
    ) -> Result<(), QviError> {
        check_notional(notional_usd)?;
        self.advance_time(ts_ns)?;
        let mag = (notional_usd / self.params.v_ref_usd).sqrt();
        self.i_perm_lead += side.sign_f64() * mag * self.params.lead_c;
        self.recompute_derived();
        self.check_finite()
    }

    /// Processes a Bybit forced liquidation (`Buy` = Long liquidated, `Sell` = Short liquidated).
    pub fn on_liquidation(
        &mut self,
        ts_ns: i64,
        side: Side,
        notional_usd: f64,
    ) -> Result<(), QviError> {
        self.on_bybit_trade(ts_ns, side.opposite(), notional_usd)
    }

    fn update_rho_ema(&mut self, prev_rho: f64, dt_sec: f64) {
        let x = dt_sec / RHO_EMA_TAU_SEC;
        if x > 0.0 {
            if x < 1e-6 {
                self.rho_ema = (1.0 - x) * self.rho_ema + 0.5 * x * (prev_rho + self.rho_t);
            } else {
                let ex = (-x).exp();
                let phi = (1.0 - ex) / x;
                self.rho_ema = ex * self.rho_ema + (1.0 - phi) * self.rho_t + (phi - ex) * prev_rho;
            }
        }
        self.drho_dt = (self.rho_t - self.rho_ema) / RHO_EMA_TAU_SEC;
    }

    fn recompute_derived(&mut self) {
        let p = &self.params;
        self.r_pos = p.alpha_self_fast * self.r_pos_fast
            + p.alpha_self_slow * self.r_pos_slow
            + p.alpha_cross_fast * self.r_neg_fast
            + p.alpha_cross_slow * self.r_neg_slow;
        self.r_neg = p.alpha_self_fast * self.r_neg_fast
            + p.alpha_self_slow * self.r_neg_slow
            + p.alpha_cross_fast * self.r_pos_fast
            + p.alpha_cross_slow * self.r_pos_slow;
        let mu_floor = p.mu_pos + p.mu_neg;
        let mu_eff = self.mu_eff();
        let frac_pos = if mu_floor > 0.0 {
            p.mu_pos / mu_floor
        } else {
            0.5
        };
        self.lambda_pos = mu_eff * frac_pos + self.r_pos;
        self.lambda_neg = mu_eff * (1.0 - frac_pos) + self.r_neg;
        let r_sum = self.r_pos + self.r_neg;
        let denom = mu_eff + r_sum;
        self.rho_t = if denom > 0.0 {
            (r_sum / denom).clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.i_trans = self.i_fast + self.i_slow;
        self.e_mech = self.i_trans - p.beta_lead * self.i_perm_lead;
    }

    fn check_finite(&self) -> Result<(), QviError> {
        let s = self;
        let ok = fin4(s.r_pos_fast, s.r_pos_slow, s.r_neg_fast, s.r_neg_slow)
            && fin4(s.r_pos, s.r_neg, s.lambda_pos, s.lambda_neg)
            && fin4(s.rho_t, s.rho_ema, s.drho_dt, s.i_fast)
            && fin4(s.i_slow, s.i_trans, s.i_perm_lead, s.e_mech)
            && s.n_base.is_finite();
        if ok {
            Ok(())
        } else {
            Err(QviError::InvalidMathInput("non-finite state".into()))
        }
    }
}

use serde::{Deserialize, Serialize};

use crate::domain::error::QviError;
use crate::domain::fees::{compute_fee_ceil_e8, compute_funding_cashflow_e8};
use crate::domain::types::{
    mul_notional_ceil, mul_notional_floor, NotionalE8, PriceE8, QtyE8, RateE8, Side,
};

/// Immutable audit record emitted for every executed fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FillRecord {
    pub ts_ns: i64,
    pub side: Side,
    pub price_e8: PriceE8,
    pub qty_e8: QtyE8,
    pub notional_e8: NotionalE8,
    pub fee_e8: NotionalE8,
    pub realized_pnl_e8: NotionalE8,
    pub drift_e8: i128,
}

/// Checked fixed-point E8 ledger enforcing zero accounting drift on every fill and funding event.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountLedger {
    initial_cash_e8: i128,
    cash_e8: i128,
    pos_e8: i128,
    open_cost_e8: i128,
    cum_buy_notional_e8: i128,
    cum_sell_notional_e8: i128,
    cum_fees_e8: i128,
    cum_funding_e8: i128,
    realized_pnl_e8: i128,
    max_abs_drift_e8: i128,
    fill_count: u64,
    funding_count: u64,
}

fn chk(v: Option<i128>) -> Result<i128, QviError> {
    v.ok_or(QviError::ArithmeticOverflow)
}

impl AccountLedger {
    /// Creates a flat ledger initialized with `initial_cash_e8`.
    pub fn new(initial_cash_e8: NotionalE8) -> Result<Self, QviError> {
        if initial_cash_e8.0 < 0 {
            return Err(QviError::InvalidMathInput(format!(
                "negative cash: {}",
                initial_cash_e8.0
            )));
        }
        Ok(Self {
            initial_cash_e8: initial_cash_e8.0,
            cash_e8: initial_cash_e8.0,
            ..Self::default()
        })
    }

    /// Applies an executed fill, updates cost basis and realized PnL, and enforces zero drift.
    pub fn apply_fill(
        &mut self,
        ts_ns: i64,
        side: Side,
        price_e8: PriceE8,
        qty_e8: QtyE8,
        fee_rate_e8: RateE8,
    ) -> Result<FillRecord, QviError> {
        if price_e8.0 <= 0 {
            return Err(QviError::InvalidPrice(price_e8.0));
        }
        if qty_e8.0 <= 0 {
            return Err(QviError::InvalidQuantity(qty_e8.0));
        }
        if fee_rate_e8.0 < 0 {
            return Err(QviError::InvalidFeeRate(fee_rate_e8.0));
        }
        let notional_e8 = match side {
            Side::Buy => mul_notional_ceil(price_e8, qty_e8)?,
            Side::Sell => mul_notional_floor(price_e8, qty_e8)?,
        };
        let fee_e8 = compute_fee_ceil_e8(notional_e8, fee_rate_e8)?;
        let (sq, sn) = (
            chk(side.sign().checked_mul(qty_e8.0))?,
            chk(side.sign().checked_mul(notional_e8.0))?,
        );
        match side {
            Side::Buy => {
                self.cum_buy_notional_e8 = chk(self.cum_buy_notional_e8.checked_add(notional_e8.0))?
            }
            Side::Sell => {
                self.cum_sell_notional_e8 =
                    chk(self.cum_sell_notional_e8.checked_add(notional_e8.0))?
            }
        }
        self.cash_e8 = chk(self
            .cash_e8
            .checked_sub(sn)
            .and_then(|v| v.checked_sub(fee_e8.0)))?;
        self.cum_fees_e8 = chk(self.cum_fees_e8.checked_add(fee_e8.0))?;
        let realized = self.update_basis(side, qty_e8.0, notional_e8.0, sq, sn)?;
        self.realized_pnl_e8 = chk(self.realized_pnl_e8.checked_add(realized))?;
        self.fill_count = self.fill_count.saturating_add(1);
        let drift_e8 = self.verify_zero_drift()?;
        Ok(FillRecord {
            ts_ns,
            side,
            price_e8,
            qty_e8,
            notional_e8,
            fee_e8,
            realized_pnl_e8: NotionalE8(realized),
            drift_e8,
        })
    }

    fn update_basis(
        &mut self,
        side: Side,
        qty: i128,
        notional: i128,
        sq: i128,
        sn: i128,
    ) -> Result<i128, QviError> {
        if self.pos_e8 == 0 || self.pos_e8.signum() == sq.signum() {
            self.pos_e8 = chk(self.pos_e8.checked_add(sq))?;
            self.open_cost_e8 = chk(self.open_cost_e8.checked_add(sn))?;
            return Ok(0);
        }
        let old_abs = chk(self.pos_e8.checked_abs())?;
        if qty <= old_abs {
            let closed = if qty == old_abs {
                self.open_cost_e8
            } else {
                chk(self.open_cost_e8.checked_mul(qty))? / old_abs
            };
            self.open_cost_e8 = chk(self.open_cost_e8.checked_sub(closed))?;
            self.pos_e8 = chk(self.pos_e8.checked_add(sq))?;
            return chk(closed.checked_neg().and_then(|v| v.checked_sub(sn)));
        }
        let close_n = chk(notional.checked_mul(old_abs))? / qty;
        let closed = self.open_cost_e8;
        self.open_cost_e8 = side.sign() * chk(notional.checked_sub(close_n))?;
        self.pos_e8 = chk(self.pos_e8.checked_add(sq))?;
        chk(closed
            .checked_neg()
            .and_then(|v| v.checked_sub(side.sign() * close_n)))
    }

    /// Applies funding settlement `CF_fund = floor(-pos * mark_price * fr)` and checks zero drift.
    pub fn apply_funding(
        &mut self,
        mark_price_e8: PriceE8,
        fr_e8: RateE8,
    ) -> Result<NotionalE8, QviError> {
        let cf = compute_funding_cashflow_e8(QtyE8(self.pos_e8), mark_price_e8, fr_e8)?;
        self.cash_e8 = chk(self.cash_e8.checked_add(cf.0))?;
        self.cum_funding_e8 = chk(self.cum_funding_e8.checked_add(cf.0))?;
        self.funding_count = self.funding_count.saturating_add(1);
        self.verify_zero_drift()?;
        Ok(cf)
    }

    /// Verifies both cashflow and PnL conservation invariants in E8.
    pub fn verify_zero_drift(&mut self) -> Result<i128, QviError> {
        let exp_cf = chk(self
            .initial_cash_e8
            .checked_add(self.cum_sell_notional_e8)
            .and_then(|v| v.checked_sub(self.cum_buy_notional_e8))
            .and_then(|v| v.checked_sub(self.cum_fees_e8))
            .and_then(|v| v.checked_add(self.cum_funding_e8)))?;
        let d_cf = chk(self.cash_e8.checked_sub(exp_cf))?;
        let exp_p = chk(self
            .initial_cash_e8
            .checked_add(self.realized_pnl_e8)
            .and_then(|v| v.checked_sub(self.cum_fees_e8))
            .and_then(|v| v.checked_add(self.cum_funding_e8)))?;
        let d_p = chk(chk(self.cash_e8.checked_add(self.open_cost_e8))?.checked_sub(exp_p))?;
        self.max_abs_drift_e8 = self
            .max_abs_drift_e8
            .max(chk(d_cf.checked_abs())?.max(chk(d_p.checked_abs())?));
        for d in [d_cf, d_p] {
            if d != 0 {
                return Err(QviError::AccountingDrift { drift_e8: d });
            }
        }
        Ok(0)
    }

    pub fn cash_e8(&self) -> NotionalE8 {
        NotionalE8(self.cash_e8)
    }
    pub fn pos_e8(&self) -> QtyE8 {
        QtyE8(self.pos_e8)
    }
    pub fn realized_pnl_e8(&self) -> NotionalE8 {
        NotionalE8(self.realized_pnl_e8)
    }
    pub fn cum_fees_e8(&self) -> NotionalE8 {
        NotionalE8(self.cum_fees_e8)
    }
    pub fn cum_funding_e8(&self) -> NotionalE8 {
        NotionalE8(self.cum_funding_e8)
    }
    pub fn max_abs_drift_e8(&self) -> i128 {
        self.max_abs_drift_e8
    }
    pub fn fill_count(&self) -> u64 {
        self.fill_count
    }
    pub fn net_pnl_e8(&self) -> NotionalE8 {
        if self.pos_e8 == 0 && self.open_cost_e8 == 0 {
            NotionalE8(self.cash_e8.saturating_sub(self.initial_cash_e8))
        } else {
            NotionalE8(
                self.realized_pnl_e8
                    .saturating_sub(self.cum_fees_e8)
                    .saturating_add(self.cum_funding_e8),
            )
        }
    }
}

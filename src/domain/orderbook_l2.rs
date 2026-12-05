use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::domain::error::QviError;
use crate::domain::types::{
    mul_notional_ceil, mul_notional_floor, NotionalE8, PriceE8, QtyE8, Side, SCALE_E8,
};

const TOP_LEVELS: usize = 50;

/// Result of sweeping a target quantity across real L2 book levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SweepResult {
    pub vwap_e8: PriceE8,
    pub filled_e8: QtyE8,
    pub notional_e8: NotionalE8,
    pub levels_used: usize,
    pub depth_exhausted: bool,
}

/// Top-50 L2 order book maintaining strict Bybit `u` sequence continuity and uncrossed invariant.
#[derive(Debug, Clone, Default)]
pub struct L2Book50 {
    symbol: String,
    bids: BTreeMap<i128, i128>,
    asks: BTreeMap<i128, i128>,
    last_seq: u64,
    last_u: u64,
    last_exch_ms: i64,
    initialized: bool,
    corrupted: bool,
}

impl L2Book50 {
    /// Creates an empty, uninitialized Top-50 L2 book for `symbol`.
    pub fn new(symbol: impl Into<String>) -> Self {
        Self {
            symbol: symbol.into(),
            ..Self::default()
        }
    }

    pub fn symbol(&self) -> &str {
        &self.symbol
    }
    pub fn is_corrupted(&self) -> bool {
        self.corrupted
    }
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }
    pub fn last_exch_ms(&self) -> i64 {
        self.last_exch_ms
    }

    /// Replaces the entire book with a validated L2 snapshot trimmed to Top-50 levels per side.
    pub fn apply_snapshot(
        &mut self,
        seq: u64,
        u: u64,
        exch_ms: i64,
        bids: &[[i64; 2]],
        asks: &[[i64; 2]],
    ) -> Result<(), QviError> {
        self.bids.clear();
        self.asks.clear();
        self.last_exch_ms = 0;
        self.initialized = false;
        self.corrupted = false;
        self.commit(seq, u, exch_ms, bids, asks, false)
    }

    /// Applies an incremental L2 delta, enforcing `u == last_u + 1` and `seq >= last_seq`.
    pub fn apply_delta(
        &mut self,
        seq: u64,
        u: u64,
        exch_ms: i64,
        bids: &[[i64; 2]],
        asks: &[[i64; 2]],
    ) -> Result<(), QviError> {
        if !self.initialized || self.corrupted {
            return Err(QviError::CorruptedBook(self.symbol.clone()));
        }
        let exp = self
            .last_u
            .checked_add(1)
            .ok_or(QviError::ArithmeticOverflow)?;
        if u != exp {
            self.corrupted = true;
            return Err(QviError::L2SequenceGap {
                symbol: self.symbol.clone(),
                expected_u: exp,
                got_u: u,
            });
        }
        if seq < self.last_seq {
            self.corrupted = true;
            return Err(QviError::CorruptedBook(format!(
                "{} seq < {}",
                self.symbol, self.last_seq
            )));
        }
        self.commit(seq, u, exch_ms, bids, asks, true)
    }

    fn commit(
        &mut self,
        seq: u64,
        u: u64,
        exch_ms: i64,
        bids: &[[i64; 2]],
        asks: &[[i64; 2]],
        del: bool,
    ) -> Result<(), QviError> {
        if let Err(e) = apply_side(&mut self.bids, bids, del)
            .and_then(|()| apply_side(&mut self.asks, asks, del))
        {
            self.corrupted = true;
            return Err(e);
        }
        while self.bids.len() > TOP_LEVELS {
            let _ = self.bids.pop_first();
        }
        while self.asks.len() > TOP_LEVELS {
            let _ = self.asks.pop_last();
        }
        self.last_seq = seq;
        self.last_u = u;
        self.last_exch_ms = exch_ms;
        self.initialized = true;
        if let (Some((&bid_e8, _)), Some((&ask_e8, _))) =
            (self.bids.iter().next_back(), self.asks.iter().next())
        {
            if bid_e8 >= ask_e8 {
                self.corrupted = true;
                return Err(QviError::CrossedOrderBook {
                    symbol: self.symbol.clone(),
                    bid_e8,
                    ask_e8,
                });
            }
        }
        Ok(())
    }

    /// Sweeps `target_qty_e8` across resting L2 liquidity and returns exact E8 VWAP and notional.
    pub fn sweep_vwap(&self, side: Side, target_qty_e8: QtyE8) -> Result<SweepResult, QviError> {
        if !self.initialized || self.corrupted {
            return Err(QviError::CorruptedBook(self.symbol.clone()));
        }
        if target_qty_e8.0 <= 0 {
            return Err(QviError::InvalidQuantity(target_qty_e8.0));
        }
        let (filled, notional, levels_used) = match side {
            Side::Buy => sweep_iter(self.asks.iter(), side, target_qty_e8.0)?,
            Side::Sell => sweep_iter(self.bids.iter().rev(), side, target_qty_e8.0)?,
        };
        if filled == 0 {
            return Err(QviError::EmptyOrderBook(self.symbol.clone()));
        }
        let scaled = notional
            .checked_mul(SCALE_E8)
            .ok_or(QviError::ArithmeticOverflow)?;
        let vwap_raw = if side == Side::Buy {
            scaled
                .checked_add(filled - 1)
                .ok_or(QviError::ArithmeticOverflow)?
                / filled
        } else {
            scaled / filled
        };
        Ok(SweepResult {
            vwap_e8: PriceE8::try_positive(vwap_raw)?,
            filled_e8: QtyE8(filled),
            notional_e8: NotionalE8(notional),
            levels_used,
            depth_exhausted: filled < target_qty_e8.0,
        })
    }

    pub fn best_bid(&self) -> Option<(PriceE8, QtyE8)> {
        (!self.corrupted && self.initialized).then(|| {
            self.bids
                .iter()
                .next_back()
                .map(|(&p, &q)| (PriceE8(p), QtyE8(q)))
        })?
    }
    pub fn best_ask(&self) -> Option<(PriceE8, QtyE8)> {
        (!self.corrupted && self.initialized).then(|| {
            self.asks
                .iter()
                .next()
                .map(|(&p, &q)| (PriceE8(p), QtyE8(q)))
        })?
    }
    pub fn mid_f64(&self) -> Option<f64> {
        Some(0.5 * (self.best_bid()?.0.to_f64() + self.best_ask()?.0.to_f64()))
    }
    pub fn half_spread_bps(&self) -> Option<f64> {
        let (b, a) = (self.best_bid()?.0.to_f64(), self.best_ask()?.0.to_f64());
        let mid = 0.5 * (b + a);
        (mid > 0.0 && a > b).then(|| ((a - b) * 0.5 / mid) * 10_000.0)
    }

    /// Computes additional L2 book-walk slippage beyond the BBO in basis points.
    pub fn l2_impact_bps(&self, side: Side, qty_e8: QtyE8) -> Option<f64> {
        let (b, a) = (self.best_bid()?.0.to_f64(), self.best_ask()?.0.to_f64());
        let mid = 0.5 * (b + a);
        let vw = self
            .sweep_vwap(side, qty_e8)
            .ok()
            .filter(|s| !s.depth_exhausted && mid > 0.0)?
            .vwap_e8
            .to_f64();
        Some(((if side == Side::Buy { vw - a } else { b - vw }) / mid * 10_000.0).max(0.0))
    }
}

fn apply_side(
    map: &mut BTreeMap<i128, i128>,
    levels: &[[i64; 2]],
    allow_del: bool,
) -> Result<(), QviError> {
    for &[rp, rq] in levels {
        let (p, q) = (i128::from(rp), i128::from(rq));
        if p <= 0 {
            return Err(QviError::InvalidPrice(p));
        }
        if q < 0 {
            return Err(QviError::InvalidQuantity(q));
        }
        if q == 0 && allow_del {
            map.remove(&p);
        } else if q > 0 {
            map.insert(p, q);
        }
    }
    Ok(())
}

fn sweep_iter<'a, I>(levels: I, side: Side, target: i128) -> Result<(i128, i128, usize), QviError>
where
    I: Iterator<Item = (&'a i128, &'a i128)>,
{
    let (mut rem, mut filled, mut notional, mut used) = (target, 0_i128, 0_i128, 0_usize);
    for (&p, &q) in levels {
        if rem == 0 {
            break;
        }
        let take = rem.min(q);
        let lvl = if side == Side::Buy {
            mul_notional_ceil(PriceE8(p), QtyE8(take))?
        } else {
            mul_notional_floor(PriceE8(p), QtyE8(take))?
        };
        filled = filled
            .checked_add(take)
            .ok_or(QviError::ArithmeticOverflow)?;
        notional = notional
            .checked_add(lvl.0)
            .ok_or(QviError::ArithmeticOverflow)?;
        rem -= take;
        used += 1;
    }
    Ok((filled, notional, used))
}

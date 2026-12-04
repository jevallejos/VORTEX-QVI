use crate::domain::error::QviError;
use crate::domain::types::{NotionalE8, PriceE8, QtyE8, RateE8, SCALE_E8};

/// Bybit VIP0 maker fee rate: 2.0 bps = 20,000 E8.
pub const VIP0_MAKER_FEE_E8: RateE8 = RateE8(20_000);
/// Bybit VIP0 taker fee rate: 5.5 bps = 55,000 E8.
pub const VIP0_TAKER_FEE_E8: RateE8 = RateE8(55_000);
/// Diagnostic zero fee rate.
pub const ZERO_FEE_E8: RateE8 = RateE8(0);

const DENOM_E16: i128 = SCALE_E8 * SCALE_E8;

fn chk(v: Option<i128>) -> Result<i128, QviError> {
    v.ok_or(QviError::ArithmeticOverflow)
}

/// Computes `ceil(notional * fee_rate / SCALE_E8)` using checked `i128` arithmetic.
pub fn compute_fee_ceil_e8(n: NotionalE8, rate: RateE8) -> Result<NotionalE8, QviError> {
    if n.0 < 0 {
        return Err(QviError::InvalidMathInput(format!(
            "negative notional_e8: {}",
            n.0
        )));
    }
    if rate.0 < 0 {
        return Err(QviError::InvalidFeeRate(rate.0));
    }
    if n.0 == 0 || rate.0 == 0 {
        return Ok(NotionalE8::ZERO);
    }
    if let Some(prod) = n.0.checked_mul(rate.0) {
        return Ok(NotionalE8(chk(prod.checked_add(SCALE_E8 - 1))? / SCALE_E8));
    }
    let hi = chk((n.0 / SCALE_E8).checked_mul(rate.0))?;
    let lo = chk(chk((n.0 % SCALE_E8).checked_mul(rate.0))?.checked_add(SCALE_E8 - 1))? / SCALE_E8;
    Ok(NotionalE8(chk(hi.checked_add(lo))?))
}

fn funding_from_hi_lo(pq_q: i128, pq_r: i128, fr: i128) -> Result<NotionalE8, QviError> {
    let term_q = chk(pq_q.checked_neg().and_then(|v| v.checked_mul(fr)))?;
    let term_r = chk(pq_r.checked_neg().and_then(|v| v.checked_mul(fr)))?.div_euclid(DENOM_E16);
    Ok(NotionalE8(chk(term_q.checked_add(term_r))?))
}

/// Computes exact funding settlement `CF_fund = floor(-q * P_mark * fr)` in E8.
///
/// Euclidean division by `SCALE_E8^2` rounds fractional satoshis toward `-infinity`.
pub fn compute_funding_cashflow_e8(
    pos_e8: QtyE8,
    mark_price_e8: PriceE8,
    fr_e8: RateE8,
) -> Result<NotionalE8, QviError> {
    if mark_price_e8.0 <= 0 {
        return Err(QviError::InvalidPrice(mark_price_e8.0));
    }
    if pos_e8.0 == 0 || fr_e8.0 == 0 {
        return Ok(NotionalE8::ZERO);
    }
    if let Some(pq) = pos_e8.0.checked_mul(mark_price_e8.0) {
        if let Some(neg) = pq.checked_mul(fr_e8.0).and_then(i128::checked_neg) {
            return Ok(NotionalE8(neg.div_euclid(DENOM_E16)));
        }
        return funding_from_hi_lo(pq.div_euclid(DENOM_E16), pq.rem_euclid(DENOM_E16), fr_e8.0);
    }
    let (q_d, q_r) = (pos_e8.0.div_euclid(SCALE_E8), pos_e8.0.rem_euclid(SCALE_E8));
    let (p_d, p_r) = (
        mark_price_e8.0.div_euclid(SCALE_E8),
        mark_price_e8.0.rem_euclid(SCALE_E8),
    );
    let mid = chk(q_d
        .checked_mul(p_r)
        .and_then(|a| q_r.checked_mul(p_d).and_then(|b| b.checked_add(a))))?;
    let rem = mid.rem_euclid(SCALE_E8) * SCALE_E8 + q_r * p_r;
    let pq_q = chk(q_d
        .checked_mul(p_d)
        .and_then(|a| a.checked_add(mid.div_euclid(SCALE_E8)))
        .and_then(|a| a.checked_add(rem.div_euclid(DENOM_E16))))?;
    funding_from_hi_lo(pq_q, rem.rem_euclid(DENOM_E16), fr_e8.0)
}

use serde::{Deserialize, Serialize};

use crate::domain::error::QviError;

/// Fixed-point E8 scaling factor ($10^8$).
pub const SCALE_E8: i128 = 100_000_000;

/// Conversion factor from basis points to E8 rate ($1\text{ bp} = 10^{-4} = 10^4\text{ E8}$).
pub const BPS_TO_E8: i128 = 10_000;

/// Fixed-point price scaled by `SCALE_E8`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PriceE8(pub i128);

impl PriceE8 {
    /// Constructs a strictly positive price in E8.
    pub fn try_positive(raw_e8: i128) -> Result<Self, QviError> {
        if raw_e8 <= 0 {
            return Err(QviError::InvalidPrice(raw_e8));
        }
        Ok(Self(raw_e8))
    }

    /// Converts an `i64` wire value into `PriceE8`.
    pub fn from_e8_i64(raw_e8: i64) -> Result<Self, QviError> {
        Self::try_positive(i128::from(raw_e8))
    }

    /// Converts a floating-point USD price into `PriceE8`.
    pub fn from_f64_rounded(price: f64) -> Result<Self, QviError> {
        if !price.is_finite() || price <= 0.0 {
            return Err(QviError::InvalidMathInput(format!(
                "non-positive price: {price}"
            )));
        }
        let scaled = (price * SCALE_E8 as f64).round();
        if !scaled.is_finite() || scaled > (i128::MAX / 2) as f64 || scaled <= 0.0 {
            return Err(QviError::ArithmeticOverflow);
        }
        Ok(Self(scaled as i128))
    }

    /// Converts back to `f64` units.
    pub fn to_f64(self) -> f64 {
        self.0 as f64 / SCALE_E8 as f64
    }
}

/// Fixed-point signed or unsigned quantity scaled by `SCALE_E8`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct QtyE8(pub i128);

impl QtyE8 {
    pub const ZERO: Self = Self(0);

    pub fn from_e8_i64(raw_e8: i64) -> Self {
        Self(i128::from(raw_e8))
    }

    pub fn to_f64(self) -> f64 {
        self.0 as f64 / SCALE_E8 as f64
    }

    pub fn abs(self) -> Result<Self, QviError> {
        self.0
            .checked_abs()
            .map(Self)
            .ok_or(QviError::ArithmeticOverflow)
    }

    pub fn is_zero(self) -> bool {
        self.0 == 0
    }

    pub fn signum(self) -> i128 {
        self.0.signum()
    }

    pub fn checked_add(self, rhs: Self) -> Result<Self, QviError> {
        self.0
            .checked_add(rhs.0)
            .map(Self)
            .ok_or(QviError::ArithmeticOverflow)
    }

    pub fn checked_sub(self, rhs: Self) -> Result<Self, QviError> {
        self.0
            .checked_sub(rhs.0)
            .map(Self)
            .ok_or(QviError::ArithmeticOverflow)
    }
}

/// Fixed-point USD notional or cash scaled by `SCALE_E8`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct NotionalE8(pub i128);

impl NotionalE8 {
    pub const ZERO: Self = Self(0);

    pub fn from_e8_i64(raw_e8: i64) -> Self {
        Self(i128::from(raw_e8))
    }

    pub fn to_f64(self) -> f64 {
        self.0 as f64 / SCALE_E8 as f64
    }

    pub fn abs(self) -> Result<Self, QviError> {
        self.0
            .checked_abs()
            .map(Self)
            .ok_or(QviError::ArithmeticOverflow)
    }

    pub fn checked_add(self, rhs: Self) -> Result<Self, QviError> {
        self.0
            .checked_add(rhs.0)
            .map(Self)
            .ok_or(QviError::ArithmeticOverflow)
    }

    pub fn checked_sub(self, rhs: Self) -> Result<Self, QviError> {
        self.0
            .checked_sub(rhs.0)
            .map(Self)
            .ok_or(QviError::ArithmeticOverflow)
    }
}

/// Dimensionless rate (fee or funding rate) scaled by `SCALE_E8`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct RateE8(pub i128);

impl RateE8 {
    pub const ZERO: Self = Self(0);

    pub fn from_e8_i64(raw_e8: i64) -> Self {
        Self(i128::from(raw_e8))
    }

    pub fn from_bps_f64(bps: f64) -> Result<Self, QviError> {
        if !bps.is_finite() {
            return Err(QviError::InvalidMathInput(format!("non-finite bps: {bps}")));
        }
        let scaled = (bps * BPS_TO_E8 as f64).round();
        if !scaled.is_finite() || scaled.abs() > (i128::MAX / 2) as f64 {
            return Err(QviError::ArithmeticOverflow);
        }
        Ok(Self(scaled as i128))
    }

    pub fn to_f64(self) -> f64 {
        self.0 as f64 / SCALE_E8 as f64
    }

    pub fn to_bps_f64(self) -> f64 {
        self.0 as f64 / BPS_TO_E8 as f64
    }
}

fn mul_notional_raw(price: PriceE8, qty: QtyE8, ceil: bool) -> Result<NotionalE8, QviError> {
    if price.0 <= 0 {
        return Err(QviError::InvalidPrice(price.0));
    }
    if qty.0 < 0 {
        return Err(QviError::InvalidQuantity(qty.0));
    }
    if qty.0 == 0 {
        return Ok(NotionalE8::ZERO);
    }
    let prod = price
        .0
        .checked_mul(qty.0)
        .ok_or(QviError::ArithmeticOverflow)?;
    let num = if ceil {
        prod.checked_add(SCALE_E8 - 1)
            .ok_or(QviError::ArithmeticOverflow)?
    } else {
        prod
    };
    Ok(NotionalE8(num / SCALE_E8))
}

/// Computes `ceil(price * qty / SCALE_E8)` for positive `price` and non-negative `qty`.
pub fn mul_notional_ceil(price: PriceE8, qty: QtyE8) -> Result<NotionalE8, QviError> {
    mul_notional_raw(price, qty, true)
}

/// Computes `floor(price * qty / SCALE_E8)` for positive `price` and non-negative `qty`.
pub fn mul_notional_floor(price: PriceE8, qty: QtyE8) -> Result<NotionalE8, QviError> {
    mul_notional_raw(price, qty, false)
}

/// Exchange venue identifier in JSONL v1 wire schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Venue {
    Bybit,
    Binance,
}

/// Order or aggressive trade side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Buy,
    Sell,
}

impl Side {
    pub fn sign(self) -> i128 {
        match self {
            Self::Buy => 1,
            Self::Sell => -1,
        }
    }

    pub fn sign_f64(self) -> f64 {
        match self {
            Self::Buy => 1.0,
            Self::Sell => -1.0,
        }
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::Buy => Self::Sell,
            Self::Sell => Self::Buy,
        }
    }
}

/// Directional trading stance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Long,
    Short,
}

impl Direction {
    pub fn entry_side(self) -> Side {
        match self {
            Self::Long => Side::Buy,
            Self::Short => Side::Sell,
        }
    }

    pub fn exit_side(self) -> Side {
        match self {
            Self::Long => Side::Sell,
            Self::Short => Side::Buy,
        }
    }

    pub fn sign(self) -> i128 {
        match self {
            Self::Long => 1,
            Self::Short => -1,
        }
    }

    pub fn sign_f64(self) -> f64 {
        match self {
            Self::Long => 1.0,
            Self::Short => -1.0,
        }
    }

    pub fn from_sign(sign: i128) -> Option<Self> {
        if sign > 0 {
            Some(Self::Long)
        } else if sign < 0 {
            Some(Self::Short)
        } else {
            None
        }
    }
}

/// Shared JSONL v1 tape record emitted by `record_qvi_funding_l2.py`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TapeEvent {
    pub v: u8,
    pub recv_ns: i64,
    pub exch_ms: i64,
    pub venue: Venue,
    pub symbol: String,
    #[serde(flatten)]
    pub body: TapePayload,
}

/// Polymorphic payload variants of JSONL v1 events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "payload", rename_all = "snake_case")]
pub enum TapePayload {
    L2Snapshot {
        seq: u64,
        u: u64,
        bids: Vec<[i64; 2]>,
        asks: Vec<[i64; 2]>,
    },
    L2Delta {
        seq: u64,
        u: u64,
        bids: Vec<[i64; 2]>,
        asks: Vec<[i64; 2]>,
    },
    Trade {
        price_e8: i64,
        qty_e8: i64,
        side: Side,
        trade_id: String,
    },
    Ticker {
        mark_price_e8: Option<i64>,
        index_price_e8: Option<i64>,
        funding_rate_e8: Option<i64>,
        next_funding_time_ms: Option<i64>,
        open_interest_e8: Option<i64>,
    },
    Liquidation {
        price_e8: i64,
        qty_e8: i64,
        side: Side,
    },
    BinanceBookTicker {
        bid_price_e8: i64,
        bid_qty_e8: i64,
        ask_price_e8: i64,
        ask_qty_e8: i64,
        update_id: u64,
    },
    BinanceAggTrade {
        price_e8: i64,
        qty_e8: i64,
        side: Side,
        agg_id: u64,
    },
}

use thiserror::Error;

/// Unified error type for VORTEX-QVI domain, infrastructure, and simulation layers.
#[derive(Debug, Error)]
pub enum QviError {
    #[error("checked i128 arithmetic overflow")]
    ArithmeticOverflow,

    #[error("accounting drift detected: drift_e8={drift_e8}")]
    AccountingDrift { drift_e8: i128 },

    #[error("invalid price in e8: {0}")]
    InvalidPrice(i128),

    #[error("invalid quantity in e8: {0}")]
    InvalidQuantity(i128),

    #[error("invalid fee rate in e8: {0}")]
    InvalidFeeRate(i128),

    #[error("invalid probability: {0}")]
    InvalidProbability(f64),

    #[error("invalid mathematical input: {0}")]
    InvalidMathInput(String),

    #[error("non-monotonic timestamp: prev_ns={prev_ns}, got_ns={got_ns}")]
    NonMonotonicTimestamp { prev_ns: i64, got_ns: i64 },

    #[error("L2 sequence gap on {symbol}: expected_u={expected_u}, got_u={got_u}")]
    L2SequenceGap {
        symbol: String,
        expected_u: u64,
        got_u: u64,
    },

    #[error("crossed order book on {symbol}: best_bid_e8={bid_e8} >= best_ask_e8={ask_e8}")]
    CrossedOrderBook {
        symbol: String,
        bid_e8: i128,
        ask_e8: i128,
    },

    #[error("corrupted order book on {0}")]
    CorruptedBook(String),

    #[error("empty or uninitialized order book side on {0}")]
    EmptyOrderBook(String),

    #[error("unsupported schema version: {0}")]
    UnsupportedSchemaVersion(u8),

    #[error("sha256 mismatch: expected={expected}, actual={actual}")]
    Sha256Mismatch { expected: String, actual: String },

    #[error("tape decompression failed: {0}")]
    TapeDecompression(String),

    #[error("missing or invalid manifest field: {0}")]
    MissingManifestField(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("CLI error: {0}")]
    CliUsage(String),
}

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::domain::error::QviError;
use crate::domain::ledger::{AccountLedger, FillRecord};
use crate::domain::orderbook_l2::L2Book50;
use crate::domain::types::{QtyE8, RateE8, Side};

const NS_PER_MS: i64 = 1_000_000;

/// Causal lifecycle reason for a simulated wire order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderReason {
    Entry,
    Exit,
    EofFlat,
}

impl OrderReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Entry => "entry",
            Self::Exit => "exit",
            Self::EofFlat => "eof_flat",
        }
    }
}

/// Order sitting on the simulated network wire until `release_ns = submit_ns + rtt_ms * 1e6`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingWireOrder {
    pub submit_ns: i64,
    pub release_ns: i64,
    pub side: Side,
    pub qty_e8: QtyE8,
    pub reason: OrderReason,
}

/// Executed fill produced strictly after `release_ns <= min(recv_ns, book_exch_ns)` against real L2 book depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutedWireFill {
    pub submit_ns: i64,
    pub release_ns: i64,
    pub exec_ns: i64,
    pub exec_exch_ns: i64,
    pub reason: OrderReason,
    pub fill: FillRecord,
}

/// FIFO causal wire queue enforcing non-zero wire-flight latency (`t_exec >= t_submit + rtt`).
#[derive(Debug, Clone, Default)]
pub struct WireExecQueue {
    pending: VecDeque<PendingWireOrder>,
}

impl WireExecQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    pub fn clear_pending(&mut self) {
        self.pending.clear();
    }

    /// Submits an order onto the simulated wire, returning its causal `release_ns`.
    pub fn submit(
        &mut self,
        submit_ns: i64,
        rtt_ms: u64,
        side: Side,
        qty_e8: QtyE8,
        reason: OrderReason,
    ) -> Result<i64, QviError> {
        if qty_e8.0 <= 0 {
            return Err(QviError::InvalidQuantity(qty_e8.0));
        }
        let rtt_ns = i64::try_from(rtt_ms)
            .ok()
            .and_then(|ms| ms.checked_mul(NS_PER_MS))
            .ok_or(QviError::ArithmeticOverflow)?;
        let release_ns = submit_ns
            .checked_add(rtt_ns)
            .ok_or(QviError::ArithmeticOverflow)?;
        self.pending.push_back(PendingWireOrder {
            submit_ns,
            release_ns,
            side,
            qty_e8,
            reason,
        });
        Ok(release_ns)
    }

    /// Drains all orders whose `release_ns <= recv_ns && release_ns <= book_exch_ns` against the current real `L2Book50`.
    pub fn drain_ready(
        &mut self,
        recv_ns: i64,
        book_exch_ns: i64,
        book: &L2Book50,
        ledger: &mut AccountLedger,
        fee_rate_e8: RateE8,
    ) -> Result<Vec<ExecutedWireFill>, QviError> {
        if self.pending.is_empty() {
            return Ok(Vec::new());
        }

        let mut ready = Vec::new();
        let mut remaining = VecDeque::with_capacity(self.pending.len());
        while let Some(order) = self.pending.pop_front() {
            if order.release_ns <= recv_ns && order.release_ns <= book_exch_ns {
                ready.push(order);
            } else {
                remaining.push_back(order);
            }
        }
        self.pending = remaining;

        let mut executed = Vec::with_capacity(ready.len());
        for order in ready {
            let sweep = book.sweep_vwap(order.side, order.qty_e8)?;
            if sweep.depth_exhausted {
                return Err(QviError::EmptyOrderBook(format!(
                    "{} depth exhausted: filled={} < target={}",
                    book.symbol(),
                    sweep.filled_e8.0,
                    order.qty_e8.0
                )));
            }
            let fill = ledger.apply_fill(
                recv_ns,
                order.side,
                sweep.vwap_e8,
                order.qty_e8,
                fee_rate_e8,
            )?;
            executed.push(ExecutedWireFill {
                submit_ns: order.submit_ns,
                release_ns: order.release_ns,
                exec_ns: recv_ns,
                exec_exch_ns: book_exch_ns,
                reason: order.reason,
                fill,
            });
        }
        Ok(executed)
    }
}

use crate::application::{sim_types::*, wire_exec::*};
use crate::domain::{error::QviError, ledger::AccountLedger, orderbook_l2::L2Book50};
use crate::domain::{qvi_controller::*, tim_hawkes::HawkesTimState, types::*};
use crate::infrastructure::qvi_tape_reader::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const PROFS: [ExecutionProfile; 4] = ExecutionProfile::all_profiles();
const VARS: [StrategyVariant; 9] = StrategyVariant::all_grid_9();

/// Return bundle for a single episode causal simulation run.
pub type EpisodeRunOutput = (EpisodeClusterReport, Vec<DecisionTrace>, Vec<FillTrace>);

type Tk = (i64, f64, f64, QtyE8);

#[derive(Clone)]
struct Slot(AccountLedger, WireExecQueue, u8);

struct Sym {
    m: SymbolManifest,
    bh: (L2Book50, HawkesTimState),
    st: (Option<PriceE8>, Option<RateE8>, f64, i64, f64, u8),
    slots: Vec<Slot>,
}

struct Ctx<'a>(i64, &'a SimConfig, bool, Vec<DecisionTrace>, Vec<FillTrace>);

/// Runs one episode causally in O(1) tape-streaming RAM with mandatory EOF flat close.
pub fn run_episode(dir: &Path, cfg: &SimConfig, cap: bool) -> Result<EpisodeRunOutput, QviError> {
    if cfg.order_notional_e8.0 <= 0 {
        return Err(QviError::InvalidMathInput("notional <= 0".into()));
    }
    let m = load_manifest(dir)?;
    if cfg.verify_sha256 {
        verify_tape_sha256(dir, &m)?;
    }
    let base = Slot(
        AccountLedger::new(cfg.initial_cash_e8)?,
        WireExecQueue::new(),
        0,
    );
    let (mut syms, mut map) = (vec![], HashMap::new());
    for sm in &m.symbols {
        let pb = (sm.predicted_fr_e8 as f64 / BPS_TO_E8 as f64).abs();
        let ok = !sm.l2_corrupted && sm.settled_fr_e8.is_some();
        if ok && (sm.is_control || pb >= cfg.fr_gate_bps) && (!sm.is_anchor_btc || sm.is_control) {
            let hw = HawkesTimState::new(cfg.tim_params)?;
            map.insert(sm.symbol.clone(), syms.len());
            syms.push(Sym {
                m: sm.clone(),
                bh: (L2Book50::new(&sm.symbol), hw),
                st: (None, None, 10.0, 0, 0.0, 0),
                slots: vec![base.clone(); 36],
            });
        }
    }
    let ts0 = m.t_settle_ms.checked_mul(1_000_000);
    let ts0 = ts0.ok_or(QviError::ArithmeticOverflow)?;
    let mut rdr = TapeStreamReader::open(&dir.join(&m.tape_file))?;
    let mut last_ns = m.window_start_ms.saturating_mul(1_000_000);
    let mut ctx = Ctx(ts0, cfg, cap, vec![], vec![]);
    while let Some(ev) = rdr.next_event()? {
        last_ns = ev.recv_ns;
        if let Some(&i) = map.get(&ev.symbol) {
            let s = &mut syms[i];
            let at_settle = s.st.5 == 0 && ev.venue == Venue::Bybit && ev.exch_ms >= m.t_settle_ms;
            if s.st.5 < 2 && !(at_settle && !settle(s)?) {
                ctx.step(s, ev)?;
            }
        }
    }
    for s in syms.iter_mut().filter(|s| s.st.5 < 2) {
        let ex_ns = book_exch_ns(&s.bh.0)?;
        for i in 0..36 {
            let sl = &mut s.slots[i];
            sl.1.clear_pending();
            let pos = sl.0.pos_e8();
            if pos.0 != 0 {
                let sd = if pos.0 > 0 { Side::Sell } else { Side::Buy };
                if let Some(bns) = ex_ns {
                    sl.1.submit(last_ns.min(bns), 0, sd, pos.abs()?, OrderReason::EofFlat)?;
                    if ctx.drain(s, i, last_ns)? && s.slots[i].0.pos_e8().0 == 0 {
                        continue;
                    }
                }
                inv(s);
                break;
            }
        }
    }
    let ep = build_ep(&m, rdr.events_read(), &syms, cfg.order_notional_e8.to_f64());
    Ok((ep, ctx.3, ctx.4))
}

/// Scans all episode subdirectories under `tapes_dir`, aggregates chronologically, and evaluates gates.
pub fn scan_tapes_dir(dir: &Path, cfg: &SimConfig, cap: bool) -> Result<ScanReport, QviError> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| Some(e.ok()?.path()).filter(|p| p.join("manifest.json").is_file()))
        .collect();
    dirs.sort();
    let (mut eps, mut decs, mut fills) = (vec![], vec![], vec![]);
    for d in dirs {
        let (ep, ds, fs) = run_episode(&d, cfg, cap)?;
        eps.push(ep);
        decs.extend(ds);
        fills.extend(fs);
    }
    eps.sort_by_key(|e| e.t_settle_ms);
    build_scan_report(eps, decs, fills)
}

fn settle(sym: &mut Sym) -> Result<bool, QviError> {
    let (Some(fr), Some(mp)) = (sym.m.settled_fr_e8, sym.st.0) else {
        inv(sym);
        return Ok(false);
    };
    for s in &mut sym.slots {
        s.0.apply_funding(mp, RateE8::from_e8_i64(fr))?;
    }
    sym.st.5 = 1;
    Ok(true)
}

fn book_exch_ns(b: &L2Book50) -> Result<Option<i64>, QviError> {
    let ms = b.last_exch_ms();
    if ms <= 0 {
        return Ok(None);
    }
    Ok(Some(
        i64::checked_mul(ms, 1_000_000).ok_or(QviError::ArithmeticOverflow)?,
    ))
}

fn inv(sym: &mut Sym) {
    sym.st.5 = 2;
    sym.slots.iter_mut().for_each(|s| s.1.clear_pending());
}

impl Ctx<'_> {
    fn step(&mut self, sym: &mut Sym, ev: TapeEvent) -> Result<(), QviError> {
        use TapePayload::*;
        let (ts, h, b) = (ev.recv_ns, &mut sym.bh.1, &mut sym.bh.0);
        let crit = ts >= self.0.saturating_sub(30_000_000_000)
            && ts <= self.0.saturating_add(180_000_000_000);
        let u = |p: i64, q: i64| (p as f64 * q as f64) / 1e16;
        let ok = match ev.body {
            L2Snapshot { seq, u, bids, asks } => {
                b.apply_snapshot(seq, u, ev.exch_ms, &bids, &asks).is_ok()
            }
            L2Delta { seq, u, bids, asks } if b.is_initialized() || crit || ts >= self.0 => {
                b.apply_delta(seq, u, ev.exch_ms, &bids, &asks).is_ok()
            }
            Trade {
                price_e8: p,
                qty_e8: q,
                side: s,
                ..
            } if p > 0 && q > 0 => return h.on_bybit_trade(ts, s, u(p, q)),
            Liquidation {
                price_e8: p,
                qty_e8: q,
                side: s,
            } if p > 0 && q > 0 => return h.on_liquidation(ts, s, u(p, q)),
            BinanceAggTrade {
                price_e8: p,
                qty_e8: q,
                side: s,
                ..
            } if p > 0 && q > 0 => return h.on_binance_trade(ts, s, u(p, q)),
            Ticker {
                mark_price_e8,
                funding_rate_e8,
                ..
            } => {
                if let Some(v) = mark_price_e8.filter(|&v| v > 0) {
                    sym.st.0 = Some(PriceE8(v as i128));
                }
                sym.st.1 = funding_rate_e8.map(RateE8::from_e8_i64).or(sym.st.1);
                return h.advance_time(ts).map(|_| ());
            }
            _ => return h.advance_time(ts).map(|_| ()),
        };
        if !ok {
            if crit || sym.slots.iter().any(|s| s.0.pos_e8().0 != 0) {
                inv(sym);
            }
            return Ok(());
        }
        sym.bh.1.advance_time(ts)?;
        let Some(mid) = sym.bh.0.mid_f64() else {
            return Ok(());
        };
        if ts > sym.st.3 && sym.st.4 > 0.0 && mid > 0.0 {
            let dt = ((ts - sym.st.3) as f64 / 1e9).max(1e-3);
            let inst = (((mid / sym.st.4).ln() * 10_000.0).abs() / dt.sqrt()).min(200.0);
            let a = 1.0 - (-dt / 10.0).exp();
            sym.st.2 = ((1.0 - a) * sym.st.2 + a * inst).clamp(1.0, 200.0);
        }
        (sym.st.3, sym.st.4) = (ts, mid);
        let n = self.1.order_notional_e8.0.checked_mul(SCALE_E8);
        let n = n.ok_or(QviError::ArithmeticOverflow)?;
        let (sp, q) = match (sym.bh.0.half_spread_bps(), PriceE8::from_f64_rounded(mid)) {
            (Some(s), Ok(p)) => (s, n / p.0),
            _ => (0.0, 0),
        };
        for i in 0..36 {
            let ready = sym.slots[i].2 < 2 && !sym.slots[i].1.has_pending();
            let ok = self.drain(sym, i, ts)?
                && (!ready || q <= 0 || self.eval(sym, i, (ts, mid, sp, QtyE8(q)))?);
            if !ok {
                inv(sym);
                return Ok(());
            }
        }
        Ok(())
    }

    fn drain(&mut self, sym: &mut Sym, i: usize, ts: i64) -> Result<bool, QviError> {
        let Some(ex_ns) = book_exch_ns(&sym.bh.0)? else {
            return Ok(true);
        };
        let (s, p, v) = (&mut sym.slots[i], PROFS[i / 9], VARS[i % 9]);
        let (q, l) = (&mut s.1, &mut s.0);
        match q.drain_ready(ts, ex_ns, &sym.bh.0, l, p.taker_fee_e8) {
            Ok(exs) => {
                if self.2 {
                    let meta = (sym.m.symbol.as_str(), sym.m.is_control);
                    exs.into_iter()
                        .for_each(|x| self.4.push(FillTrace::from_exec(meta, (p.id, v.id), x)));
                }
                Ok(true)
            }
            Err(e @ (QviError::AccountingDrift { .. } | QviError::ArithmeticOverflow)) => Err(e),
            Err(_) => {
                s.1.clear_pending();
                s.2 = 2;
                Ok(s.0.pos_e8().0 == 0)
            }
        }
    }

    fn eval(&mut self, sym: &mut Sym, i: usize, tk: Tk) -> Result<bool, QviError> {
        let ((ts, mid, spr, eq), prof, var) = (tk, PROFS[i / 9], VARS[i % 9]);
        let fr = sym.m.settled_fr_e8.map(RateE8::from_e8_i64);
        let fr_s = if sym.st.5 == 1 { fr } else { None };
        let (alpha, req_dir, st, end, s3) =
            var.eval_ctx(self.0, sym.bh.1.e_mech, sym.bh.1.i_trans, sym.st.1, fr_s);
        let sl = &mut sym.slots[i];
        let pos = sl.0.pos_e8();
        let rev = if pos.0 > 0 { Side::Sell } else { Side::Buy };
        if pos.0 != 0 && ts >= end && (!s3 || sym.st.5 == 1) {
            sl.2 = 2;
            sl.1.submit(ts, prof.rtt_ms, rev, pos.abs()?, OrderReason::Exit)?;
            return Ok(prof.rtt_ms != 0 || self.drain(sym, i, ts)?);
        }
        let post_ok = sym.st.5 >= 1 && sym.bh.0.last_exch_ms() >= self.0 / 1_000_000;
        let open_ok = if s3 { sym.st.5 == 0 } else { post_ok };
        let (sd, qt, act, rsn) = if pos.0 != 0 {
            (rev, pos.abs()?, "exit", OrderReason::Exit)
        } else if let Some(rd) = req_dir.filter(|_| ts >= st && ts < end && open_ok) {
            (rd.entry_side(), eq, "entry", OrderReason::Entry)
        } else {
            return Ok(true);
        };
        let Some(imp) = sym.bh.0.l2_impact_bps(sd, qt) else {
            return Ok(true);
        };
        let inv_r = (pos.0 as f64 / SCALE_E8 as f64) * mid / self.1.order_notional_e8.to_f64();
        let inp = QviMarketInput {
            expected_alpha_bps: alpha,
            half_spread_bps: spr,
            l2_impact_bps: imp,
            taker_fee_bps: prof.taker_fee_e8.to_bps_f64(),
            maker_fee_bps: prof.maker_fee_e8.to_bps_f64(),
            sigma_bps: sym.st.2,
            tau_rem_sec: (end.saturating_sub(ts) as f64 / 1e9).max(0.0),
            inventory_ratio: inv_r,
            rho_t: sym.bh.1.rho_t,
            drho_dt: sym.bh.1.drho_dt,
        };
        let s1 = var.family == StrategyFamily::S1PostSettleTimRebound;
        let (d, e, a) = match decide_with_hawkes_gate(&self.1.qvi_params, &inp, s1) {
            QviDecision::ImpulsiveTaker {
                direction: d,
                edge_bps: e,
                net_advantage_bps: a,
            } if (pos.0 == 0 && req_dir == Some(d)) || (pos.0 != 0 && d.entry_side() == rev) => {
                (d, e, a)
            }
            _ => return Ok(true),
        };
        sym.slots[i].2 = if pos.0 == 0 { 1 } else { 2 };
        let side = if pos.0 == 0 { d.entry_side() } else { rev };
        if self.2 {
            self.3.push(DecisionTrace {
                symbol: sym.m.symbol.clone(),
                profile_id: prof.id,
                variant_id: var.id.into(),
                ts_ns: ts,
                action: act.into(),
                edge_bps: e,
                net_advantage_bps: a,
            });
        }
        sym.slots[i].1.submit(ts, prof.rtt_ms, side, qt, rsn)?;
        Ok(prof.rtt_ms != 0 || self.drain(sym, i, ts)?)
    }
}

fn build_ep(m: &EpisodeManifest, evs: u64, syms: &[Sym], nf: f64) -> EpisodeClusterReport {
    let inv_c = syms.iter().filter(|s| s.st.5 == 2).count();
    let vh0 = syms.iter().filter(|s| s.st.5 < 2 && s.m.is_control).count();
    let vtr = syms.len() - inv_c - vh0;
    let (mut slots, mut ed) = (Vec::with_capacity(36), 0_i128);
    for pos in 0..36 {
        let (mut acc, mut dr, mut fl) = ([(0.0_f64, 0_usize); 2], 0_i128, 0_u64);
        for sym in syms {
            let (s, k) = (&sym.slots[pos], usize::from(sym.m.is_control));
            dr = dr.max(s.0.max_abs_drift_e8());
            fl += s.0.fill_count();
            if sym.st.5 < 2 {
                acc[k].0 += (s.0.net_pnl_e8().to_f64() / nf) * 10_000.0;
                acc[k].1 += 1;
            }
        }
        ed = ed.max(dr);
        slots.push(SlotClusterMetrics {
            profile_id: PROFS[pos / 9].id,
            variant_id: VARS[pos % 9].id.into(),
            treatment_mean_bps: (acc[0].1 > 0).then(|| acc[0].0 / acc[0].1 as f64),
            control_mean_bps: (acc[1].1 > 0).then(|| acc[1].0 / acc[1].1 as f64),
            max_abs_drift_e8: dr,
            fill_count: fl,
        });
    }
    EpisodeClusterReport {
        episode_id: m.episode_id.clone(),
        cluster_hour_utc: m.cluster_hour_utc.clone(),
        t_settle_ms: m.t_settle_ms,
        events_read: evs,
        valid_treatment_symbols: vtr,
        valid_control_symbols: vh0,
        invalidated_symbols: inv_c,
        max_abs_drift_e8: ed,
        slots,
    }
}

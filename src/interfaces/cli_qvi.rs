use std::path::PathBuf;

use serde::Serialize;

use crate::application::falsifier_qvi::scan_tapes_dir;
use crate::application::sim_types::{ExecutionProfile, ScanReport, SimConfig, StrategyVariant};
use crate::domain::error::QviError;
use crate::domain::fees::{VIP0_MAKER_FEE_E8, VIP0_TAKER_FEE_E8};
use crate::domain::stats::{
    t_crit_for_m, ALPHA_FWER, DSR_PASS_THRESHOLD, MIN_CLUSTERS_FOR_PASS, M_CUM, M_GRID, M_PRIOR,
};
use crate::domain::types::{NotionalE8, SCALE_E8};

#[derive(Serialize)]
struct ChassisInfo<'a> {
    engine: &'a str,
    version: &'a str,
    scale_e8: i128,
    vip0_maker_bps: f64,
    vip0_taker_bps: f64,
    m_prior: usize,
    m_grid: usize,
    m_cum: usize,
    alpha_fwer: f64,
    t_crit_311: f64,
    min_clusters_for_pass: usize,
    dsr_pass_threshold: f64,
    profiles: Vec<ExecutionProfile>,
    variants: Vec<StrategyVariant>,
}

/// Executes the `chassis-info` subcommand displaying immutable constitutional constants.
pub fn run_chassis_info(args: &[String]) -> Result<i32, QviError> {
    let mut json_out = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json_out = true,
            "--help" | "-h" => {
                println!("USAGE: vortex-qvi chassis-info [--json]");
                return Ok(0);
            }
            other => return Err(QviError::CliUsage(format!("unknown flag: {other}"))),
        }
    }

    let t_crit_311 = t_crit_for_m(M_CUM, ALPHA_FWER)?;
    let info = ChassisInfo {
        engine: "VORTEX-QVI",
        version: env!("CARGO_PKG_VERSION"),
        scale_e8: SCALE_E8,
        vip0_maker_bps: VIP0_MAKER_FEE_E8.to_bps_f64(),
        vip0_taker_bps: VIP0_TAKER_FEE_E8.to_bps_f64(),
        m_prior: M_PRIOR,
        m_grid: M_GRID,
        m_cum: M_CUM,
        alpha_fwer: ALPHA_FWER,
        t_crit_311,
        min_clusters_for_pass: MIN_CLUSTERS_FOR_PASS,
        dsr_pass_threshold: DSR_PASS_THRESHOLD,
        profiles: ExecutionProfile::all_profiles().to_vec(),
        variants: StrategyVariant::all_grid_9().to_vec(),
    };

    if json_out {
        println!("{}", serde_json::to_string_pretty(&info)?);
        return Ok(0);
    }

    println!("ENGINE={} VERSION={}", info.engine, info.version);
    println!(
        "SCALE_E8={} VIP0_MAKER_BPS={:.2} VIP0_TAKER_BPS={:.2}",
        info.scale_e8, info.vip0_maker_bps, info.vip0_taker_bps
    );
    println!(
        "M_PRIOR={} M_GRID={} M_CUM={} ALPHA_FWER={:.4} T_CRIT_311={:.6}",
        info.m_prior, info.m_grid, info.m_cum, info.alpha_fwer, info.t_crit_311
    );
    println!(
        "MIN_CLUSTERS_FOR_PASS={} DSR_PASS_THRESHOLD={:.2}",
        info.min_clusters_for_pass, info.dsr_pass_threshold
    );
    println!("PROFILES:");
    for p in &info.profiles {
        println!(
            "  - {} rtt_ms={} maker_bps={:.2} taker_bps={:.2} is_binding={}",
            p.name,
            p.rtt_ms,
            p.maker_fee_e8.to_bps_f64(),
            p.taker_fee_e8.to_bps_f64(),
            p.is_binding
        );
    }
    println!("GRID_VARIANTS ({}):", info.variants.len());
    for v in &info.variants {
        println!("  - {} ({:?}, {}s)", v.id, v.family, v.window_sec);
    }
    Ok(0)
}

fn usd_to_notional_e8(usd: f64, label: &str) -> Result<NotionalE8, QviError> {
    if !usd.is_finite() || usd <= 0.0 {
        return Err(QviError::CliUsage(format!("{label} must be finite > 0")));
    }
    let scaled = (usd * SCALE_E8 as f64).round();
    if !scaled.is_finite() || scaled <= 0.0 || scaled > (i128::MAX / 2) as f64 {
        return Err(QviError::ArithmeticOverflow);
    }
    Ok(NotionalE8(scaled as i128))
}

fn parse_scan_args(args: &[String]) -> Result<(PathBuf, SimConfig, bool), QviError> {
    let mut tapes_dir: Option<PathBuf> = None;
    let mut cfg = SimConfig::default();
    let mut json_out = false;
    let mut idx = 0_usize;

    while idx < args.len() {
        match args[idx].as_str() {
            "--help" | "-h" => {
                return Err(QviError::CliUsage(
                    "scan-qvi-funding options shown below".into(),
                ));
            }
            "--tapes" => {
                idx += 1;
                let val = args
                    .get(idx)
                    .ok_or_else(|| QviError::CliUsage("--tapes requires a directory".into()))?;
                tapes_dir = Some(PathBuf::from(val));
            }
            "--initial-cash-usd" => {
                idx += 1;
                let raw = args.get(idx).ok_or_else(|| {
                    QviError::CliUsage("--initial-cash-usd requires value".into())
                })?;
                let usd: f64 = raw
                    .parse()
                    .map_err(|_| QviError::CliUsage(format!("invalid float: {raw}")))?;
                cfg.initial_cash_e8 = usd_to_notional_e8(usd, "initial-cash-usd")?;
            }
            "--notional-usd" => {
                idx += 1;
                let raw = args
                    .get(idx)
                    .ok_or_else(|| QviError::CliUsage("--notional-usd requires value".into()))?;
                let usd: f64 = raw
                    .parse()
                    .map_err(|_| QviError::CliUsage(format!("invalid float: {raw}")))?;
                cfg.order_notional_e8 = usd_to_notional_e8(usd, "notional-usd")?;
            }
            "--fr-gate-bps" => {
                idx += 1;
                let raw = args
                    .get(idx)
                    .ok_or_else(|| QviError::CliUsage("--fr-gate-bps requires value".into()))?;
                let bps: f64 = raw
                    .parse()
                    .map_err(|_| QviError::CliUsage(format!("invalid float: {raw}")))?;
                if !bps.is_finite() || bps < 0.0 {
                    return Err(QviError::CliUsage("fr-gate-bps must be >= 0".into()));
                }
                cfg.fr_gate_bps = bps;
            }
            "--no-verify-sha256" => cfg.verify_sha256 = false,
            "--json" => json_out = true,
            other => return Err(QviError::CliUsage(format!("unknown flag: {other}"))),
        }
        idx += 1;
    }

    let dir = tapes_dir.ok_or_else(|| QviError::CliUsage("--tapes <DIR> is required".into()))?;
    Ok((dir, cfg, json_out))
}

fn print_scan_report(report: &ScanReport) {
    println!("GLOBAL_MAX_ABS_DRIFT_E8={}", report.global_max_abs_drift_e8);
    println!(
        "EPISODES_SCANNED={} VALID_TREATMENT_CLUSTERS={} VALID_CONTROL_CLUSTERS={} BINDING_ANY_PASS={}",
        report.episode_count,
        report.valid_treatment_clusters,
        report.valid_control_clusters,
        report.binding_any_pass
    );
    for prof in &report.profiles {
        println!(
            "\nPROFILE={} rtt_ms={} is_binding={} max_abs_drift_e8={}",
            prof.profile_name, prof.rtt_ms, prof.is_binding, prof.max_abs_drift_e8
        );
        println!(
            "  {:<10} {:>3} {:>9} {:>9} {:>8} {:>9} {:>7} {:>9} {:>8} {:<16}",
            "VARIANT",
            "N",
            "MEAN_BPS",
            "MED_BPS",
            "T_HAC",
            "T_CRIT",
            "DSR_311",
            "N_MIN_311",
            "H0_T",
            "VERDICT"
        );
        for v in &prof.variants {
            let n_min = if v.n_min_311 == u64::MAX {
                "INF".to_string()
            } else {
                v.n_min_311.to_string()
            };
            println!(
                "  {:<10} {:>3} {:>9.3} {:>9.3} {:>8.3} {:>9.4} {:>7.4} {:>9} {:>8.3} {:?}",
                v.variant_id,
                v.n_clusters,
                v.mean_bps,
                v.median_bps,
                v.t_hac,
                v.t_crit_holm,
                v.dsr_311,
                n_min,
                v.h0_t_hac,
                v.verdict
            );
        }
    }
}

/// Executes `scan-qvi-funding` over a directory of recorded funding episodes.
pub fn run_scan_qvi_funding(args: &[String]) -> Result<i32, QviError> {
    let (tapes_dir, cfg, json_out) = parse_scan_args(args)?;
    let report = scan_tapes_dir(&tapes_dir, &cfg, false)?;
    if json_out {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_scan_report(&report);
    }
    if report.global_max_abs_drift_e8 != 0 {
        return Err(QviError::AccountingDrift {
            drift_e8: report.global_max_abs_drift_e8,
        });
    }
    Ok(0)
}

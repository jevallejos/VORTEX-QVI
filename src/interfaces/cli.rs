use crate::domain::error::QviError;
use crate::interfaces::cli_qvi;

fn print_usage() {
    println!("vortex-qvi - VORTEX-QVI causal HJB-QVI + TIM + Hawkes funding falsifier");
    println!();
    println!("USAGE:");
    println!("  vortex-qvi chassis-info [--json]");
    println!(
        "  vortex-qvi scan-qvi-funding --tapes <DIR> [--initial-cash-usd <F64>] \
         [--notional-usd <F64>] [--fr-gate-bps <F64>] [--no-verify-sha256] [--json]"
    );
}

/// Entrypoint for the `vortex-qvi` CLI binary returning OS exit status.
pub fn run_cli() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "--help" || args[0] == "-h" {
        print_usage();
        return 0;
    }

    let result = match args[0].as_str() {
        "chassis-info" => cli_qvi::run_chassis_info(&args[1..]),
        "scan-qvi-funding" => cli_qvi::run_scan_qvi_funding(&args[1..]),
        other => Err(QviError::CliUsage(format!("unknown subcommand: {other}"))),
    };

    match result {
        Ok(code) => code,
        Err(QviError::CliUsage(msg)) => {
            eprintln!("error: {msg}");
            print_usage();
            2
        }
        Err(err) => {
            eprintln!("error: {err}");
            1
        }
    }
}

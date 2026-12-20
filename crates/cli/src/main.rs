use clap::Parser;
use openkart_cli::{execute, Cli};
use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(feature = "perf-timing")]
    openkart_runtime::perf_timing::event(format_args!("main"));
    match execute(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("openkart: {err}");
            ExitCode::FAILURE
        }
    }
}

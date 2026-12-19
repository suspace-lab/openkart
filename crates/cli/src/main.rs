use clap::Parser;
use openkart_cli::{execute, Cli};
use std::process::ExitCode;

fn main() -> ExitCode {
    match execute(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("openkart: {err}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> std::process::ExitCode {
    #[cfg(feature = "perf-timing")]
    openkart_runtime::perf_timing::event(format_args!("main"));
    openkart_cli::run_cli()
}

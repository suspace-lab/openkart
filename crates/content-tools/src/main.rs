use openkart_content_tools::{pack, verify};
use std::{
    io::{self, Write},
    process::ExitCode,
};
fn failure(
    verb: &str,
    code: &str,
    status: u8,
    field: Option<&str>,
    message: &str,
    committed: bool,
) -> ExitCode {
    let report = serde_json::json!({"schema":"openkart.error/1","command":["content",verb],"code":code,"exitCode":status,"field":field,"message":message,"retryable":false,"committed":committed});
    let _ = writeln!(io::stderr().lock(), "{report}");
    ExitCode::from(status)
}

fn main() -> ExitCode {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let verb = match args.first().and_then(|s| s.to_str()) {
        Some("pack") => "pack",
        Some("verify") => "verify",
        _ => "tools",
    };
    let result = match args.as_slice() {
        [verb, src, flag, dest] if verb == "pack" && flag == "--output" => pack(src, dest),
        [verb, dir] if verb == "verify" => verify(dir),
        _ => {
            return failure(
                verb,
                "usage",
                2,
                None,
                "Expected pack DIR --output NEW_DIR or verify DIR",
                false,
            );
        }
    };
    match result {
        Ok(v) => {
            if writeln!(
                io::stdout().lock(),
                "{}",
                serde_json::to_string(&v.report).unwrap()
            )
            .is_err()
            {
                return failure(
                    verb,
                    "io_error",
                    6,
                    None,
                    "Cannot write stdout",
                    verb == "pack",
                );
            }
            ExitCode::SUCCESS
        }
        Err(e) => failure(
            verb,
            e.code,
            e.exit_code(),
            (!e.field.is_empty()).then_some(e.field.as_str()),
            &e.message,
            false,
        ),
    }
}

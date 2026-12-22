use openkart_content_tools::{pack, verify};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let result = match args.as_slice() {
        [verb, src, flag, dest] if verb == "pack" && flag == "--output" => pack(src, dest),
        [verb, dir] if verb == "verify" => verify(dir),
        _ => {
            eprintln!("Usage: openkart-content-tools pack DIR --output NEW_DIR | verify DIR");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(v) => {
            println!("{}", serde_json::to_string(&v.report).unwrap());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(e.exit_code())
        }
    }
}

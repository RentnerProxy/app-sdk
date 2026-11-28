use app_sdk_tooling::{contracts, policy, security};
use rentnerproxy_artifacts::{invalid, read_request};
use serde_json::Value;
use std::io::{self, Write};
use std::process::ExitCode;

fn execute(operation: &str, input: Value) -> io::Result<Value> {
    let (domain, command) = operation
        .split_once('-')
        .ok_or_else(|| invalid("Expected a native tooling operation"))?;
    match domain {
        "policy" => policy::execute(command, input),
        "contracts" => contracts::execute(command, input),
        "security" => security::execute(command, input),
        _ => Err(invalid("Unknown native tooling operation")),
    }
}

fn run() -> io::Result<()> {
    let operation = std::env::args()
        .nth(1)
        .ok_or_else(|| invalid("Expected a native tooling operation"))?;
    let result = execute(&operation, read_request(io::stdin().lock())?)?;
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    serde_json::to_writer(&mut stdout, &result)?;
    stdout.flush()
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

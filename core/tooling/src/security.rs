pub(crate) use rentnerproxy_artifacts::invalid;
use serde_json::Value;
use std::io;

pub(crate) fn string<'a>(input: &'a Value, key: &str) -> io::Result<&'a str> {
    input[key]
        .as_str()
        .ok_or_else(|| invalid(format!("Missing {key}")))
}

pub(crate) fn lower_hex(value: &str, size: usize) -> bool {
    value.len() == size
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn checksum(input: &Value) -> io::Result<Value> {
    let expected = string(input, "expected")?;
    if !lower_hex(expected, 64)
        || rentnerproxy_artifacts::file_identity(
            std::path::Path::new(string(input, "path")?),
            1024 * 1024 * 1024,
        )?
        .sha256
            != expected
    {
        return Err(invalid("Artifact SHA-256 mismatch"));
    }
    Ok(Value::Null)
}

pub fn execute(operation: &str, input: Value) -> io::Result<Value> {
    match operation {
        "checksum" => checksum(&input),
        _ => Err(invalid("Unknown security operation")),
    }
}

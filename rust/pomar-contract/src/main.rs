use std::io::{self, BufRead, Read, Write};
use std::process::ExitCode;

use serde_json::Value;

fn field<'a>(object: &'a Value, key: &str) -> Option<&'a Value> {
    object.get(key).or_else(|| {
        object
            .as_object()?
            .iter()
            .find_map(|(name, value)| name.eq_ignore_ascii_case(key).then_some(value))
    })
}

fn port_number(port: &Value, key: &str) -> Option<u16> {
    u16::try_from(field(port, key)?.as_u64()?).ok()
}

fn ports_accepted(input: &Value) -> Option<bool> {
    let mode = field(input, "mode")?.as_str()?;
    let entries = field(input, "ports")?.as_array()?;
    if !(1..=8).contains(&entries.len()) {
        return Some(false);
    }
    let ports = entries
        .iter()
        .map(|entry| Some((port_number(entry, "host")?, port_number(entry, "guest")?)))
        .collect::<Option<Vec<_>>>()?;
    Some(pomar_contract::valid_ports(mode, &ports))
}

fn reply(line: &[u8]) -> &'static str {
    let request = match serde_json::from_slice::<Value>(line) {
        Ok(value) if value.is_object() || value.is_null() => value,
        _ => return r#"{"error":"invalid_request"}"#,
    };
    match field(&request, "operation") {
        Some(Value::String(operation)) if operation == "ports.validate" => {
            if field(&request, "input").and_then(ports_accepted) == Some(true) {
                r#"{"accepted":true}"#
            } else {
                r#"{"accepted":false}"#
            }
        }
        None | Some(Value::Null | Value::String(_)) => r#"{"error":"unsupported_operation"}"#,
        _ => r#"{"error":"invalid_request"}"#,
    }
}

fn run(input: &mut impl BufRead, output: &mut impl Write) -> io::Result<()> {
    const LIMIT: usize = 1 << 20;
    let mut line = Vec::new();
    loop {
        line.clear();
        if input
            .by_ref()
            .take(LIMIT as u64)
            .read_until(b'\n', &mut line)?
            == 0
        {
            return Ok(());
        }
        if line.len() == LIMIT && line.last() != Some(&b'\n') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "request line too long",
            ));
        }
        writeln!(output, "{}", reply(&line))?;
        output.flush()?;
    }
}

fn main() -> ExitCode {
    match run(&mut io::stdin().lock(), &mut io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}

mod decoder;

use std::io::{self, BufRead, Read, Write};
use std::process::ExitCode;

use serde_json::Value;

fn port_number(port: &Value, key: &str) -> Option<u16> {
    u16::try_from(port.get(key)?.as_u64()?).ok()
}

fn ports_accepted(input: &Value) -> Option<bool> {
    let mode = input.get("mode")?.as_str()?;
    let entries = input.get("ports")?.as_array()?;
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
    let request = match decoder::request(line) {
        Some(value) if value.is_object() || value.is_null() => value,
        _ => return r#"{"error":"invalid_request"}"#,
    };
    match request.get("operation") {
        Some(Value::String(operation)) if operation == "ports.validate" => {
            if request.get("input").and_then(ports_accepted) == Some(true) {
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
            input.skip_until(b'\n')?;
            writeln!(output, r#"{{"error":"invalid_request"}}"#)?;
            output.flush()?;
            continue;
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

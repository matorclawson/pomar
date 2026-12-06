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

fn disk_accepted(input: &Value) -> Option<bool> {
    Some(pomar_contract::valid_disk(
        field(input, "name")?.as_str()?,
        field(input, "path")?.as_str()?,
        field(input, "destination")?.as_str()?,
        field(input, "bytes")?.as_i64()?,
    ))
}

fn strings(value: Option<&Value>) -> Option<Vec<String>> {
    match value {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(value) => value
            .as_array()?
            .iter()
            .map(|v| match v {
                Value::Null => Some(String::new()),
                Value::String(s) => Some(s.clone()),
                _ => None,
            })
            .collect(),
    }
}

fn arguments(input: &Value) -> Option<Vec<String>> {
    if !input.is_object() && !input.is_null() {
        return None;
    }
    let process = field(input, "process").unwrap_or(&Value::Null);
    if !process.is_object() && !process.is_null() {
        return None;
    }
    strings(field(process, "Env"))?;
    for key in ["WorkingDir", "User"] {
        if field(process, key).is_some_and(|v| !v.is_string() && !v.is_null()) {
            return None;
        }
    }
    for key in ["ExposedPorts", "Volumes"] {
        if field(process, key).is_some_and(|v| !v.is_object() && !v.is_null()) {
            return None;
        }
    }
    Some(pomar_contract::image_arguments(
        strings(field(process, "Entrypoint"))?,
        strings(field(process, "Cmd"))?,
        strings(field(input, "override"))?,
    ))
}

fn reply(line: &[u8]) -> String {
    let request = match serde_json::from_slice::<Value>(line) {
        Ok(value) if value.is_object() || value.is_null() => value,
        _ => return r#"{"error":"invalid_request"}"#.to_owned(),
    };
    match field(&request, "operation") {
        Some(Value::String(operation)) if operation == "ports.validate" => {
            if field(&request, "input").and_then(ports_accepted) == Some(true) {
                r#"{"accepted":true}"#.to_owned()
            } else {
                r#"{"accepted":false}"#.to_owned()
            }
        }
        Some(Value::String(operation)) if operation == "disk.validate" => {
            serde_json::json!({"accepted": field(&request,"input").and_then(disk_accepted) == Some(true)}).to_string()
        }
        Some(Value::String(operation)) if operation == "image.arguments" => {
            match field(&request,"input").and_then(arguments) {
                Some(argv) => serde_json::json!({"argv": argv}).to_string().replace('&', "\\u0026").replace('<', "\\u003c").replace('>', "\\u003e").replace(char::from_u32(0x2028).unwrap(),"\\u2028").replace(char::from_u32(0x2029).unwrap(),"\\u2029"),
                None => r#"{"error":"invalid_input"}"#.to_owned(),
            }
        }
        None | Some(Value::Null | Value::String(_)) => r#"{"error":"unsupported_operation"}"#.to_owned(),
        _ => r#"{"error":"invalid_request"}"#.to_owned(),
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

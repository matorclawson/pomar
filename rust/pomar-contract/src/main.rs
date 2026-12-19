mod decoder;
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

fn string_field<'a>(object: &'a Value, key: &str) -> Option<&'a str> {
    match field(object, key) {
        None | Some(Value::Null) => Some(""),
        Some(v) => v.as_str(),
    }
}

fn project_plan(input: &Value) -> Option<Value> {
    if !input.is_object() && !input.is_null() {
        return None;
    }
    let p = field(input, "project").unwrap_or(&Value::Null);
    if !p.is_object() && !p.is_null() {
        return None;
    }
    let project = pomar_contract::project::Project {
        schema: string_field(p, "schema")?,
        target: string_field(p, "target")?,
        class: string_field(p, "class")?,
        mirror: string_field(p, "mirror")?,
        reference: string_field(p, "ref")?,
        sha: string_field(p, "sha")?,
    };
    let task = string_field(input, "task")?;
    string_field(input, "digest")?;
    let mut command = Vec::new();
    if let Some(tasks) = field(p, "tasks").filter(|v| !v.is_null()) {
        for (key, value) in tasks.as_object()? {
            let args = strings(Some(value))?;
            if key == task {
                command = args;
            }
        }
    }
    let plan = project.plan(
        &command,
        string_field(input, "id")?,
        string_field(input, "socket")?,
    );
    Some(
        serde_json::json!({"ready":plan.issues.is_empty(), "issues":plan.issues, "argv":plan.argv}),
    )
}

fn encode(value: Value) -> String {
    value
        .to_string()
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

fn reply(line: &[u8]) -> String {
    let request = match decoder::request(line) {
        Some(value) if value.is_object() || value.is_null() => value,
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
                Some(argv) => encode(serde_json::json!({"argv": argv})),
                None => r#"{"error":"invalid_input"}"#.to_owned(),
            }
        }
        Some(Value::String(operation)) if operation == "project.plan" => {
            field(&request,"input").and_then(project_plan).map(encode)
                .unwrap_or_else(|| r#"{"error":"invalid_input"}"#.to_owned())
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

#[test]
fn tagged_decoder_rejects_and_recovers() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../contracts/v1/cases/ports-decoder.json"
    ))
    .unwrap();
    assert_eq!(cases.len(), 6);
    let mut input = vec![];
    for c in cases {
        let line = c["line_hex"].as_str().unwrap();
        input.extend(
            (0..line.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&line[i..i + 2], 16).unwrap()),
        );
        input.push(b'\n');
    }
    let mut output = vec![];
    run(&mut input.as_slice(), &mut output).unwrap();
    let expected = "{\"error\":\"invalid_request\"}\n".repeat(5) + "{\"accepted\":true}\n";
    assert_eq!(output, expected.as_bytes());
}

// Local owner-only stdio bridge. Reuse the CLI boundary, including admission,
// custody and incarnation checks. Never forward child stderr to an MCP peer.
use super::*;
use std::{
    env,
    io::BufRead,
    process::{Command, Stdio},
};
const VERSION: &str = "2025-06-18";
const MAX: usize = 1 << 20;
fn specs() -> Vec<Value> {
    let definitions = [
        ("rpc_call", "One fenced JSON-RPC request and matching response", "name incarnation request timeout_ms?"),
        ("venue_status", "Read capacity and current reservations", ""),
        (
            "cred_put",
            "Import an operator-approved auth directory or named environment field",
            "id agent env? dir?",
        ),
        ("cred_ls", "List credential metadata only", ""),
        ("cred_rm", "Delete an unused host credential record", "id"),
        (
            "seat_create",
            "Create a new retained checkout using a trusted profile",
            "name config",
        ),
        ("seat_up", "Start a stopped seat", "name cred? mode?"),
        ("seat_recover", "Reconcile an uncertain dead seat owner", "name incarnation"),
        ("seat_status", "Read seat status", "name"),
        (
            "seat_stop",
            "Stop the current incarnation and retain its workspace",
            "name incarnation?",
        ),
        ("seat_rm", "Permanently remove a stopped workspace", "name"),
        (
            "seat_rotate_cred",
            "Restart with an authorized credential binding",
            "name cred mode?",
        ),
        (
            "seat_switch",
            "Restart on a compatible profile and retain files",
            "name config cred? mode?",
        ),
        (
            "seat_diff",
            "Read a private patch against HEAD as base64",
            "name incarnation?",
        ),
        (
            "session_state",
            "Read private snapshot or RPC listener status",
            "name incarnation?",
        ),
        (
            "session_send",
            "Send fenced PTY input from a reviewed state",
            "name incarnation expect_epoch expect_seq data paste?",
        ),
        (
            "ci_run",
            "Start an offline guest command",
            "config argv timeout? outputs?",
        ),
        ("ci_recover", "Reconcile an uncertain dead attempt owner", "id"),
        ("ci_wait", "Wait for an attempt to finish", "id"),
        ("ci_result", "Read the signed result", "id"),
        (
            "turn_incident",
            "Read an ended turn's incident history from the daemon",
            "turn venue_id seat incarnation",
        ),
        (
            "turn_incidents",
            "List the turns whose incidents the daemon retains, a page at a time",
            "venue_id limit? after?",
        ),
    ];
    definitions.into_iter().map(|(name,desc,fields)|{
 let mut props=json!({});let mut required=vec![];
 for item in fields.split_whitespace(){
 let k=item.trim_end_matches('?');
 if item==k{required.push(k)}
 props[k]=match k{
 "request"=>json!({"type":"object","required":["jsonrpc","id","method"]}),
 "timeout_ms"=>json!({"type":"integer","minimum":1,"maximum":120000}),
 "agent"=>json!({"type":"string","enum":["agy","claude","codex"]}),
 "mode"=>json!({"type":"string","enum":["pty","rpc"]}),
 "limit"=>json!({"type":"integer","minimum":1,"maximum":256}),
 "expect_epoch"|"expect_seq"|"timeout"=>json!({"type":"integer","minimum":0}),
 "paste"=>json!({"type":"boolean"}),
 "argv"|"outputs"=>json!({"type":"array","items":{"type":"string"}}),
 _=>json!({"type":"string","minLength":1})
 }}
 json!({"name":format!("pomar_{name}"),"description":desc,"inputSchema":{"type":"object","properties":props,"required":required,"additionalProperties":false}})
 }).collect()
}
fn validate(name: &str, a: &Value) -> Result {
    let bad = || io::Error::other("invalid tool arguments");
    let spec = specs()
        .into_iter()
        .find(|v| v["name"] == name)
        .ok_or_else(bad)?;
    let schema = &spec["inputSchema"];
    for k in schema["required"].as_array().unwrap() {
        ensure(a.get(k.as_str().unwrap()).is_some(), "missing argument")?
    }
    for (k, v) in a.as_object().ok_or_else(bad)? {
        let rule = &schema["properties"][k];
        ensure(
            match rule["type"].as_str() {
                Some("string") => {
                    v.as_str()
                        .is_some_and(|s| !s.is_empty() && !s.contains('\0'))
                        && rule["enum"].as_array().is_none_or(|e| e.contains(v))
                }
                Some("object") => rpc_call::valid_request(v),
                Some("boolean") => v.is_boolean(),
                // Hold a number to the bounds its schema advertises.
                Some("integer") => v.as_u64().is_some_and(|n| {
                    n >= rule["minimum"].as_u64().unwrap_or(0)
                        && rule["maximum"].as_u64().is_none_or(|max| n <= max)
                }),
                Some("array") => v.as_array().is_some_and(|arr| {
                    arr.len() <= 128
                        && arr
                            .iter()
                            .all(|x| x.as_str().is_some_and(|s| !s.contains('\0')))
                }),
                _ => false,
            },
            "invalid argument",
        )?
    }
    Ok(())
}
fn incident_args(a: &Value) -> [&str; 9] {
    let s = |key: &str| a[key].as_str().unwrap_or_default();
    [
        "turn",
        "incident",
        s("turn"),
        "--venue-id",
        s("venue_id"),
        "--seat",
        s("seat"),
        "--incarnation",
        s("incarnation"),
    ]
}
fn incidents_args(a: &Value) -> Vec<String> {
    let mut args: Vec<String> = ["turn", "incidents"].map(Into::into).into();
    for (key, flag) in [("venue_id", "--venue-id"), ("after", "--after")] {
        if let Some(v) = a[key].as_str() {
            args.extend([flag.into(), v.into()]);
        }
    }
    if let Some(n) = a["limit"].as_u64() {
        args.extend(["--limit".into(), n.to_string()]);
    }
    args
}
fn call(name: &str, a: &Value) -> Result<Value> {
    validate(name, a)?;
    let s = |key: &str| a[key].as_str().unwrap_or_default();
    if matches!(name, "pomar_session_state" | "pomar_session_send") || a["mode"] == "pty" {
        ensure(!persistent::open()?.rpc_only(), "RPC-only venue")?;
    }
    let mut cmd = Command::new(env::current_exe()?);
    let request;
    let mut input = "";
    let id = s("id");
    let seat = s("name");
    let tool = &name[6..];
    match tool {
        "rpc_call" => {
            request = format!("{}\n", a["request"]);
            ensure(request.len() <= rpc_call::MAX_LINE, "oversize request")?;
            input = &request;
            cmd.args(["session", "rpc-call", seat, "--incarnation", s("incarnation")]);
            if let Some(n) = a["timeout_ms"].as_u64() {
                cmd.args(["--timeout-ms", &n.to_string()]);
            }
        }
        "venue_status" => {
            cmd.arg("status");
        }
        "cred_ls" => {
            cmd.args(["cred", "ls"]);
        }
        "cred_rm" => {
            cmd.args(["cred", "rm", id]);
        }
        "cred_put" => {
            cmd.args(["cred", "put", id, "--agent", s("agent")]);
            if let Some(k) = a["env"].as_str() {
                ensure(
                    !k.contains('=')
                        && env::var("POMAR_MCP_AUTH_KEYS")
                            .is_ok_and(|v| v.split(',').any(|x| x == k)),
                    "unauthorized field",
                )?;
                cmd.args(["--env", k]);
            }
            if let Some(d) = a["dir"].as_str() {
                ensure(
                    env::var("POMAR_MCP_AUTH_DIR").as_deref() == Ok(d),
                    "unauthorized directory",
                )?;
                cmd.args(["--dir", d]);
            }
        }
        "seat_create" => {
            cmd.args([
                "seat",
                "profile",
                seat,
                "--config",
                s("config"),
                "--create-workspace",
            ]);
        }
        "session_send" => {
            input = s("data");
            ensure(input.len() <= 4096, "oversize input")?;
            cmd.args([
                "session",
                if a["paste"] == true { "paste" } else { "send" },
                seat,
                "--incarnation",
                s("incarnation"),
                "--expect-epoch",
                &a["expect_epoch"].to_string(),
                "--expect-seq",
                &a["expect_seq"].to_string(),
            ]);
        }
        "ci_run" => {
            cmd.args(["run", "--config", s("config")]);
            if let Some(n) = a["timeout"].as_u64() {
                cmd.args(["--timeout", &n.to_string()]);
            }
            if let Some(outputs) = a["outputs"].as_array() {
                for o in outputs {
                    cmd.args(["--output", o.as_str().unwrap()]);
                }
            }
            cmd.arg("--");
            for v in a["argv"].as_array().unwrap() {
                cmd.arg(v.as_str().unwrap());
            }
        }
        "ci_recover" => {
            cmd.args(["attempt", "recover", id]);
        }
        "ci_wait" => {
            cmd.args(["wait", id]);
        }
        "ci_result" => {
            cmd.args(["attempt", "result", id]);
        }
        // The daemon's own method, through the CLI: the caller names the whole scope.
        "turn_incident" => {
            cmd.args(incident_args(a));
        }
        "turn_incidents" => {
            cmd.args(incidents_args(a));
        }
        _ => {
            let (group, op) = tool.split_once('_').unwrap();
            cmd.args([group, &op.replace('_', "-"), seat]);
            for k in ["incarnation", "config", "cred", "mode"] {
                if let Some(v) = a[k].as_str() {
                    cmd.arg(format!("--{k}")).arg(v);
                }
            }
        }
    }
    for k in [
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "GOOGLE_API_KEY",
        "GEMINI_API_KEY",
        "AGY_ADC_AUTH",
    ] {
        if tool != "cred_put" || k != s("env") {
            cmd.env_remove(k);
        }
    }
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .stdin(Stdio::piped())
        .spawn()?;
    let sent = child.stdin.take().unwrap().write_all(input.as_bytes());
    let out = child.wait_with_output()?;
    sent?;
    ensure(
        out.status.success() || (tool == "ci_wait" && !out.stdout.is_empty()),
        "tool refused",
    )?;
    let value = match tool {
        "ci_run" => {
            json!({"id":std::str::from_utf8(&out.stdout).map_err(io::Error::other)?.trim()})
        }
        "seat_diff" => json!({"encoding":"base64","patch":base64(&out.stdout)}),
        _ if out.stdout.is_empty() => json!({"ok":true}),
        _ => serde_json::from_slice(&out.stdout).map_err(io::Error::other)?,
    };
    Ok(value)
}
fn base64(b: &[u8]) -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for x in b.chunks(3) {
        let bits = (u32::from(x[0]) << 16)
            | (u32::from(*x.get(1).unwrap_or(&0)) << 8)
            | u32::from(*x.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i > x.len() {
                '='
            } else {
                ABC[((bits >> (18 - 6 * i)) & 63) as usize] as char
            });
        }
    }
    out
}
fn respond(q: &Value, state: &mut u8) -> Option<Value> {
    let id = &q["id"];
    let err = |code: i32, message: &str| {
        Some(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}))
    };
    if q["jsonrpc"] != "2.0"
        || !q["method"].is_string()
        || !(id.is_null() || id.is_string() || id.is_i64())
    {
        return err(-32600, "Invalid request");
    }
    let method = q["method"].as_str()?;
    if q.get("id").is_none() {
        if method == "notifications/initialized" && *state == 1 {
            *state = 2
        }
        return None;
    }
    let p = &q["params"];
    let value = match method {
        "initialize" if *state == 0 => {
            *state = 1;
            let version = match p["protocolVersion"].as_str() {
                Some(v @ ("2024-11-05" | "2025-03-26" | "2025-11-25")) => v,
                _ => VERSION,
            };
            json!({"protocolVersion":version,"capabilities":{"tools":{"listChanged":false}},"serverInfo":{"name":"pomar","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        _ if *state != 2 => return err(-32002, "Initialize first"),
        "tools/list" => {
            let Ok(v) = persistent::open() else { return err(-32603, "Venue unavailable") };
            let mut tools = specs();
            if v.rpc_only() {
                tools.retain(|t| t["name"] != "pomar_session_send" && t["name"] != "pomar_session_state");
                for t in &mut tools {
                    let props = &mut t["inputSchema"]["properties"];
                    if props.get("mode").is_some() {
                        props["mode"]["enum"] = json!(["rpc"]);
                    }
                }
            }
            json!({"tools":tools})
        },
        "tools/call" => {
            let Some(name) = p["name"].as_str() else {
                return err(-32602, "Invalid parameters");
            };
            let args = p.get("arguments").cloned().unwrap_or(json!({}));
            if validate(name, &args).is_err() {
                return err(-32602, "Invalid tool or arguments");
            }
            match call(name, &args) {
                Ok(v) => json!({"content":[{"type":"text","text":v.to_string()}],"isError":false}),
                Err(_) => {
                    json!({"content":[{"type":"text","text":"Pomar refused or could not complete the operation"}],"isError":true})
                }
            }
        }
        _ => return err(-32601, "Method not found"),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":value}))
}
pub fn serve() -> Result {
    let _venue = env::var_os("POMAR_VENUE").ok_or_else(|| io::Error::other("set POMAR_VENUE"))?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut state = 0;
    loop {
        let mut buf = vec![];
        if Read::by_ref(&mut input)
            .take((MAX + 1) as u64)
            .read_until(b'\n', &mut buf)?
            == 0
        {
            break;
        }
        ensure(buf.len() <= MAX, "oversize request")?;
        let reply = match serde_json::from_slice(&buf) {
            Ok(q) => respond(&q, &mut state),
            Err(_) => Some(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}),
            ),
        };
        if let Some(v) = reply {
            writeln!(output, "{v}")?;
            output.flush()?
        }
    }
    Ok(())
}
#[test]
fn schema() {
    assert_eq!(specs().len(), 22);
    assert!(validate("pomar_session_send", &json!({"name":"demo","data":"y"})).is_err());
    assert!(validate(
        "pomar_cred_put",
        &json!({"id":"demo","agent":"codex","secret":"bad"})
    )
    .is_err());
    assert_eq!(base64(b"abcde"), "YWJjZGU=");
}

#[test]
fn turn_incident_needs_and_forwards_the_whole_scope() {
    let a = json!({"turn":"t-1","venue_id":"v-1","seat":"demo","incarnation":"i-1"});
    assert!(validate("pomar_turn_incident", &a).is_ok());
    for key in ["turn", "venue_id", "seat", "incarnation"] {
        let mut partial = a.clone();
        partial.as_object_mut().unwrap().remove(key);
        assert!(validate("pomar_turn_incident", &partial).is_err(), "{key}");
    }
    assert_eq!(
        incident_args(&a).join(" "),
        "turn incident t-1 --venue-id v-1 --seat demo --incarnation i-1"
    );
}

#[test]
fn turn_incidents_forwards_the_venue_and_the_page() {
    let mut a = json!({"venue_id":"v-1"});
    assert!(validate("pomar_turn_incidents", &a).is_ok());
    assert!(validate("pomar_turn_incidents", &json!({})).is_err());
    assert_eq!(incidents_args(&a).join(" "), "turn incidents --venue-id v-1");
    a["after"] = json!("t-9");
    a["limit"] = json!(2);
    assert!(validate("pomar_turn_incidents", &a).is_ok());
    assert_eq!(
        incidents_args(&a).join(" "),
        "turn incidents --venue-id v-1 --after t-9 --limit 2"
    );
    a["limit"] = json!("2");
    assert!(validate("pomar_turn_incidents", &a).is_err());
    for (limit, ok) in [(0, false), (1, true), (256, true), (257, false)] {
        a["limit"] = json!(limit);
        assert_eq!(validate("pomar_turn_incidents", &a).is_ok(), ok, "{limit}");
    }
}

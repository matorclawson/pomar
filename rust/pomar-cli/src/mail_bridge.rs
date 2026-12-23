//! `pomar mail-bridge`: deliver OpenAgentInbox messages to a seat as turns.
//!
//! One message is one ACP turn through `pomar acp-bridge`. The workspace change
//! leaves the guest only as `seat diff`; nothing is applied or published here.
//! A message is claimed in the state file before its turn is submitted and is
//! never submitted again, so a crash loses a turn instead of repeating it.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
};

const STEP: Duration = Duration::from_secs(300);
const MAX_OUTPUT: u64 = 8 * 1024 * 1024;

#[derive(Default)]
struct Options {
    mailbox: String,
    seat: String,
    venue: String,
    cred: Option<String>,
    pomar: String,
    oai: String,
    senders: Vec<String>,
    prefix: String,
    state: PathBuf,
    out: PathBuf,
    turn_timeout: u64,
    interval: u64,
    auto_approve: bool,
    allow_dirty: bool,
    once: bool,
}

fn parse(args: &[&str]) -> Result<Options> {
    let mut o = Options {
        pomar: std::env::current_exe()?.to_string_lossy().into_owned(),
        oai: "oai".into(),
        turn_timeout: 1800,
        interval: 30,
        ..Options::default()
    };
    let mut it = args.iter();
    while let Some(&flag) = it.next() {
        match flag {
            "--auto-approve" => o.auto_approve = true,
            "--once" => o.once = true,
            "--allow-dirty" => o.allow_dirty = true,
            _ => {
                let v = it
                    .next()
                    .ok_or_else(|| io::Error::other("mail-bridge flag needs a value"))?
                    .to_string();
                match flag {
                    "--mailbox" => o.mailbox = v,
                    "--seat" => o.seat = v,
                    "--venue" => o.venue = v,
                    "--cred" => o.cred = Some(v),
                    "--pomar" => o.pomar = v,
                    "--oai" => o.oai = v,
                    "--allow-sender" => o.senders.push(v),
                    "--subject-prefix" => o.prefix = v,
                    "--state" => o.state = v.into(),
                    "--out" => o.out = v.into(),
                    "--turn-timeout" | "--interval" => {
                        let n = v
                            .parse()
                            .ok()
                            .filter(|n| (1..=86400).contains(n))
                            .ok_or_else(|| io::Error::other("invalid mail-bridge seconds"))?;
                        if flag == "--interval" {
                            o.interval = n
                        } else {
                            o.turn_timeout = n
                        }
                    }
                    _ => return Err(io::Error::other("unknown mail-bridge flag")),
                }
            }
        }
    }
    ensure(
        valid(&o.seat)
            && !o.mailbox.is_empty()
            && !o.venue.is_empty()
            && !o.senders.is_empty()
            && !o.state.as_os_str().is_empty()
            && !o.out.as_os_str().is_empty(),
        "mail-bridge needs --mailbox --seat --venue --allow-sender --state --out",
    )?;
    Ok(o)
}

/// Stop only the child this process started.
fn reap(child: &mut Child, limit: Duration) -> Option<std::process::ExitStatus> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if start.elapsed() < limit => thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn run(program: &str, args: &[&str], venue: &str) -> Result<Vec<u8>> {
    let mut child = Command::new(program)
        .args(args)
        .env("POMAR_VENUE", venue)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("no child output"))?;
    let reader = thread::spawn(move || {
        let mut out = vec![];
        stdout
            .take(MAX_OUTPUT + 1)
            .read_to_end(&mut out)
            .map(|_| out)
    });
    let status = reap(&mut child, STEP);
    let out = reader
        .join()
        .map_err(|_| io::Error::other("child reader failed"))??;
    ensure(status.is_some_and(|s| s.success()), "command failed")?;
    ensure(out.len() as u64 <= MAX_OUTPUT, "command output too large")?;
    Ok(out)
}

fn oai(o: &Options, words: &[&str]) -> Result<Vec<u8>> {
    let mut args = vec!["--seat", o.mailbox.as_str()];
    args.extend_from_slice(words);
    run(&o.oai, &args, &o.venue)
}

fn json_of(bytes: &[u8]) -> Result<Value> {
    serde_json::from_slice(bytes).map_err(|_| io::Error::other("invalid JSON"))
}

fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .ok_or_else(|| io::Error::other("missing message field"))
}

/// Allowlisted unclaimed messages, oldest first. Only the newest page is read.
fn pending(o: &Options, done: &Value) -> Result<Vec<Value>> {
    let inbox = json_of(&oai(o, &["inbox"])?)?;
    let mut rows: Vec<Value> = inbox["rows"]
        .as_array()
        .ok_or_else(|| io::Error::other("invalid inbox"))?
        .iter()
        .filter(|r| {
            o.senders.iter().any(|s| r["src"] == s.as_str())
                && r["subject"].as_str().is_some_and(|s| s.starts_with(&o.prefix))
                // The id names a patch file.
                && r["id"].as_str().is_some_and(|id| valid(id) && done.get(id).is_none())
        })
        .cloned()
        .collect();
    rows.sort_by_key(|r| r["seq"].as_u64());
    Ok(rows)
}

fn save_state(path: &Path, state: &Value) -> Result {
    let mut name = path.as_os_str().to_owned();
    name.push(".new");
    let tmp = PathBuf::from(name);
    let mut f = File::options()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    serde_json::to_writer_pretty(&mut f, state)?;
    f.sync_all()?;
    fs::rename(&tmp, path)
}

/// A one-time option only: the bridge never grants a standing permission.
fn choose(options: &Value, allow: bool) -> Value {
    let kind = if allow { "allow_once" } else { "reject_once" };
    options
        .as_array()
        .and_then(|a| a.iter().find(|x| x["kind"] == kind))
        .map_or(json!({"outcome":"cancelled"}), |x| {
            json!({"outcome":"selected","optionId":x["optionId"]})
        })
}

struct Outcome {
    stop_reason: String,
    allowed: u64,
    denied: u64,
}

fn turn(o: &Options, body: &str) -> Result<Outcome> {
    let timeout_ms = (o.turn_timeout * 1000).to_string();
    let mut args = vec![
        "acp-bridge",
        "--seat",
        &o.seat,
        "--venue",
        &o.venue,
        "--auto-wake",
        "--turn-timeout-ms",
        &timeout_ms,
    ];
    if let Some(cred) = &o.cred {
        args.extend(["--cred", cred]);
    }
    // The default refuses a workspace with changes that were never landed.
    if o.allow_dirty {
        args.extend(["--work-policy", "allow-dirty"]);
    }
    let mut child = Command::new(&o.pomar)
        .args(args)
        .env("POMAR_VENUE", &o.venue)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let result = converse(o, body, &mut child);
    // EOF lets the bridge close its turn.
    drop(child.stdin.take());
    reap(&mut child, Duration::from_secs(200));
    result
}

fn converse(o: &Options, body: &str, child: &mut Child) -> Result<Outcome> {
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("no bridge output"))?;
    let mut stdin = child
        .stdin
        .as_ref()
        .ok_or_else(|| io::Error::other("no bridge input"))?;
    let (send, lines) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line.map_or(true, |l| send.send(l).is_err()) {
                break;
            }
        }
    });
    let (mut allowed, mut denied) = (0, 0);
    let mut call = |id: u64, method: &str, params: Value, limit: u64| -> Result<Value> {
        let request = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        writeln!(stdin, "{request}")?;
        let end = Instant::now() + Duration::from_secs(limit);
        loop {
            let line = lines
                .recv_timeout(end.saturating_duration_since(Instant::now()))
                .map_err(|_| io::Error::other(format!("{method}: no answer")))?;
            let frame = json_of(line.as_bytes())?;
            if frame.get("method").is_some() && frame.get("id").is_some() {
                let outcome = if frame["method"] == "session/request_permission" {
                    let outcome = choose(&frame["params"]["options"], o.auto_approve);
                    if o.auto_approve && outcome["outcome"] == "selected" {
                        allowed += 1
                    } else {
                        denied += 1
                    }
                    outcome
                } else {
                    json!({"outcome":"cancelled"})
                };
                let reply = json!({"jsonrpc":"2.0","id":frame["id"],"result":{"outcome":outcome}});
                writeln!(stdin, "{reply}")?;
            } else if frame["id"] == id {
                if let Some(error) = frame.get("error") {
                    let why: String = error["message"]
                        .as_str()
                        .unwrap_or("")
                        .chars()
                        .take(160)
                        .collect();
                    return Err(io::Error::other(format!("{method} refused: {why}")));
                }
                return Ok(frame["result"].clone());
            }
        }
    };
    call(
        0,
        "initialize",
        json!({"protocolVersion":1,"clientCapabilities":{}}),
        400,
    )?;
    let session = call(1, "session/new", json!({"cwd":"/work","mcpServers":[]}), 120)?;
    let result = call(
        2,
        "session/prompt",
        json!({"sessionId":session["sessionId"],"prompt":[{"type":"text","text":body}]}),
        o.turn_timeout + 30,
    )?;
    Ok(Outcome {
        stop_reason: result["stopReason"]
            .as_str()
            .unwrap_or("unknown")
            .into(),
        allowed,
        denied,
    })
}

fn export(o: &Options, ident: &str) -> Result<(PathBuf, String)> {
    let patch = run(&o.pomar, &["seat", "diff", &o.seat], &o.venue)?;
    let path = o.out.join(format!("{ident}.patch"));
    let mut f = File::options()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)?;
    f.write_all(&patch)?;
    f.sync_all()?;
    Ok((path, format!("{:x}", Sha256::digest(&patch))))
}

fn handle(o: &Options, row: &Value, state: &mut Value) -> Result<Value> {
    let ident = text(row, "id")?;
    let message = json_of(&oai(o, &["read", ident])?)?;
    let body = text(&message, "body")?;
    let mut record = json!({"src":row["src"],"status":"claimed",
        "body_sha256":format!("{:x}", Sha256::digest(body.as_bytes()))});
    state[ident] = record.clone();
    save_state(&o.state, state)?;
    match turn(o, body) {
        Ok(t) => {
            record["status"] = json!("done");
            record["stop_reason"] = json!(t.stop_reason);
            record["allowed"] = json!(t.allowed);
            record["denied"] = json!(t.denied);
        }
        Err(e) => {
            record["status"] = json!("failed");
            record["error"] = json!(e.to_string());
        }
    }
    // Export and park even after a failed turn: the workspace may have changed.
    match export(o, ident) {
        Ok((path, hash)) => {
            record["patch"] = json!(path);
            record["patch_sha256"] = json!(hash);
        }
        Err(e) => record["diff_error"] = json!(e.to_string()),
    }
    match run(&o.pomar, &["seat", "park", &o.seat], &o.venue) {
        Ok(_) => record["parked"] = json!(true),
        Err(e) => {
            record["parked"] = json!(false);
            record["park_error"] = json!(e.to_string());
        }
    }
    state[ident] = record.clone();
    save_state(&o.state, state)?;
    Ok(record)
}

fn report(o: &Options, row: &Value, record: &Value) -> Result {
    let mut body = format!("Pomar seat {}", o.seat);
    for k in [
        "status",
        "stop_reason",
        "allowed",
        "denied",
        "patch_sha256",
        "parked",
        "error",
        "diff_error",
        "park_error",
    ] {
        if let Some(v) = record.get(k) {
            let shown = v.as_str().map_or_else(|| v.to_string(), str::to_owned);
            body.push_str(&format!("\n{k}: {shown}"));
        }
    }
    let subject: String = format!("Re: {}", text(row, "subject")?)
        .chars()
        .take(200)
        .collect();
    oai(
        o,
        &["reply", text(row, "id")?, text(row, "src")?, &subject, &body],
    )?;
    Ok(())
}

pub(crate) fn command(args: &[&str]) -> Result {
    let o = parse(args)?;
    if !o.out.is_dir() {
        owner::mkdir(&o.out)?;
    }
    loop {
        let mut state = match fs::read(&o.state) {
            Ok(bytes) => json_of(&bytes)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => json!({}),
            Err(e) => return Err(e),
        };
        ensure(state.is_object(), "invalid mail-bridge state")?;
        for row in pending(&o, &state)? {
            let record = handle(&o, &row, &mut state)?;
            let mut line = record.clone();
            line["id"] = row["id"].clone();
            println!("{line}");
            let replied = report(&o, &row, &record);
            // A seat in an unknown state must not receive more input.
            ensure(record["parked"] == true, "seat not parked, bridge stopped")?;
            replied?;
        }
        if o.once {
            return Ok(());
        }
        thread::sleep(Duration::from_secs(o.interval));
    }
}

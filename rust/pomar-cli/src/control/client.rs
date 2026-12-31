use super::*;

pub(crate) fn cli(args: &[&str]) -> Result<bool> {
    // An explicit root selects the local venue, independently of any daemon.
    if matches!(args, ["venue", "status", rest @ ..] if rest.contains(&"-root") || rest.contains(&"--root")) {
        return Ok(false);
    }
    let lifecycle = matches!(
        args,
        ["seats", ..]
            | ["venue", "status", ..]
            | [
                "seat",
                "up" | "wake" | "stop" | "status" | "diff" | "recover" | "park" | "hibernate",
                ..
            ]
    );
    let required = matches!(
        args,
        ["serve" | "turn" | "daemon" | "events", ..] | ["seat", "wake" | "park" | "hibernate", ..]
    );
    if !(required || lifecycle) || args.contains(&"-actor") {
        return Ok(false);
    }
    let mut a = args.to_vec();
    let mut socket = env::var_os("POMAR_SOCKET").map(PathBuf::from);
    if let Some(i) = a.iter().position(|k| *k == "--socket") {
        ensure(i + 1 < a.len(), "missing socket")?;
        socket = Some(PathBuf::from(a[i + 1]));
        a.drain(i..i + 2);
    }
    let serving = a.first() == Some(&"serve");
    if !required
        && socket.is_none()
        && !env::var_os("POMAR_VENUE").is_some_and(|v| PathBuf::from(v).join("pomar.sock").exists())
    {
        return Ok(false);
    }
    if serving {
        if let Some(i) = a.iter().position(|k| *k == "--venue") {
            ensure(i + 1 < a.len(), "missing venue")?;
            // Before any threads are started.
            env::set_var("POMAR_VENUE", a[i + 1]);
            a.drain(i..i + 2);
        }
    }
    let path = socket
        .or_else(|| env::var_os("POMAR_VENUE").map(|v| PathBuf::from(v).join("pomar.sock")))
        .ok_or_else(|| io::Error::other("set POMAR_VENUE or --socket"))?;
    let mut p = json!({});
    let (method, mut rest, allowed) = match a.as_slice() {
        ["serve", r @ ..] => (
            "serve".to_owned(),
            r,
            "idle-ttl max-active-seats max-turn-ms",
        ),
        ["daemon", op @ ("status" | "stop"), r @ ..] => (
            format!("daemon.{op}"),
            r,
            if *op == "stop" { "grace-ms" } else { "" },
        ),
        ["turn", "start", name, r @ ..] => {
            p["seat"] = json!(name);
            (
                "turn.start".into(),
                r,
                "input expect-id until-field timeout-ms incarnation idempotency-key auto-wake",
            )
        }
        ["turn", "reply", id, r @ ..] => {
            p["turn_id"] = json!(id);
            ("turn.reply".into(), r, "input expect-seq")
        }
        ["turn", "list", r @ ..] => ("turn.list".into(), r, "active seat"),
        // The whole scope is named by the caller; none of it is looked up.
        ["turn", "incident", id, r @ ..] => {
            p["schema"] = json!("pomar.incident/v2");
            p["turn"] = json!(id);
            ("turn.incident".into(), r, "venue-id seat incarnation")
        }
        ["turn", "incidents", r @ ..] => {
            p["schema"] = json!("pomar.incident/v2");
            ("turn.incidents".into(), r, "venue-id limit after")
        }
        ["turn", op @ ("stream" | "wait" | "cancel" | "status"), id, r @ ..] => {
            p["turn_id"] = json!(id);
            let (op, flags) = match *op {
                "stream" => ("subscribe", "from-seq"),
                "wait" => ("wait", "timeout-ms"),
                _ => (*op, ""),
            };
            (format!("turn.{op}"), r, flags)
        }
        ["events", r @ ..] => ("events.subscribe".into(), r, "since seat"),
        ["venue", "status", r @ ..] => ("venue.status".into(), r, ""),
        ["seats", r @ ..] => ("seat.list".into(), r, ""),
        ["seat", op, name, r @ ..] if lifecycle => {
            p["name"] = json!(name);
            (
                format!("seat.{op}"),
                r,
                if *op == "wake" {
                    // Wake only from this predecessor; checked with the seat held.
                    "mode cred incarnation"
                } else if *op == "up" {
                    "mode cred"
                } else {
                    "incarnation"
                },
            )
        }
        _ => return Err(io::Error::other("invalid control command")),
    };
    while let [flag, tail @ ..] = rest {
        let raw = flag.strip_prefix("--").unwrap_or("");
        let k = raw.replace('-', "_");
        ensure(
            allowed.split_whitespace().any(|f| f == raw) && p.get(&k).is_none(),
            "unknown or repeated option",
        )?;
        if matches!(raw, "active" | "auto-wake") {
            p[k] = json!(true);
            rest = tail;
            continue;
        }
        let [val, more @ ..] = tail else {
            return Err(io::Error::other("missing value"));
        };
        p[k] = match raw {
            "grace-ms" | "idle-ttl" | "max-active-seats" | "max-turn-ms" | "from-seq"
            | "timeout-ms" | "expect-seq" | "since" | "limit" => json!(val.parse::<u64>().map_err(io::Error::other)?),
            "expect-id" => serde_json::from_str(val)?,
            _ => json!(val),
        };
        rest = more;
    }
    if method == "turn.incident" {
        let o = p.as_object_mut().unwrap();
        let venue = o.remove("venue_id");
        ensure(
            venue.is_some() && o.contains_key("seat") && o.contains_key("incarnation"),
            "turn incident needs --venue-id, --seat and --incarnation",
        )?;
        p["venue"] = venue.unwrap_or_default();
    }
    if method == "turn.incidents" {
        let o = p.as_object_mut().unwrap();
        let venue = o.remove("venue_id");
        ensure(venue.is_some(), "turn incidents needs --venue-id")?;
        o.entry("limit").or_insert(json!(100));
        p["venue"] = venue.unwrap_or_default();
    }
    if serving {
        serve(&path, &p)?;
        return Ok(true);
    }
    if matches!(method.as_str(), "turn.start" | "turn.reply") {
        let mut b = Vec::new();
        let limit = (wire::INPUT + 1) as u64;
        match p["input"].as_str().unwrap_or("-") {
            "-" => io::stdin().take(limit).read_to_end(&mut b)?,
            f => File::open(f)?.take(limit).read_to_end(&mut b)?,
        };
        p.as_object_mut().unwrap().remove("input");
        let frames = wire::frames(&b)?;
        ensure(method != "turn.reply" || frames.len() <= 16, "reply frame limit")?;
        p["payload"] = json!(frames);
    }
    endpoint(&path)?;
    let mut conn =
        pomar_local::dial(&path, pomar_local::effective_uid()).map_err(io::Error::other)?;
    conn.set_write_timeout(Some(Duration::from_secs(10)))?;
    write_line(&mut conn, &json!({"method":method,"params":p}))?;
    let mut reader = BufReader::new(conn);
    let mut buf = vec![];
    loop {
        buf.clear();
        let n = Read::by_ref(&mut reader)
            .take(36 * 1024 * 1024)
            .read_until(b'\n', &mut buf)?;
        if n == 0 && method == "events.subscribe" {
            break;
        }
        ensure(buf.ends_with(b"\n"), "daemon disconnected")?;
        let out: Value = serde_json::from_slice(&buf)?;
        if let Some(msg) = out["error"].as_str() {
            return Err(io::Error::other(msg.to_owned()));
        }
        if method == "turn.subscribe" && out["event"] == "turn.consumed" {
            ensure(out["turn_id"] == p["turn_id"] && out["seq"].as_u64().is_some(), "invalid consumed confirmation")?;
            break;
        }
        if method == "seat.diff" {
            let hex = out["patch_hex"]
                .as_str()
                .ok_or_else(|| io::Error::other("missing patch"))?;
            ensure(hex.len() % 2 == 0 && hex.is_ascii(), "invalid patch")?;
            let patch = hex
                .as_bytes()
                .chunks_exact(2)
                .map(|c| {
                    u8::from_str_radix(std::str::from_utf8(c).unwrap(), 16)
                        .map_err(io::Error::other)
                })
                .collect::<Result<Vec<_>>>()?;
            io::stdout().write_all(&patch)?;
            break;
        }
        io::stdout().write_all(&buf)?;
        if method == "turn.wait" {
            ensure(out["status"] == "completed", "turn did not complete")?;
        }
        if method != "events.subscribe"
            && !(method == "turn.subscribe" && out["event"] == "turn.delta")
        {
            break;
        }
    }
    Ok(true)
}

#[test]
fn turn_incident_sends_exactly_the_scope_it_was_given() -> Result {
    let dir = env::temp_dir()
        .canonicalize()?
        .join(persistent::random("cli")?);
    owner::mkdir(&dir)?;
    let path = dir.join("s");
    let socket = path.to_str().unwrap();
    let scope = [
        "--venue-id",
        "v-1",
        "--seat",
        "demo",
        "--incarnation",
        "i-1",
    ];
    let mut args = vec!["turn", "incident", "t-1", "--socket", socket];
    // A partial scope is refused before anything is dialled.
    args.extend(&scope[..4]);
    assert!(cli(&args)
        .unwrap_err()
        .to_string()
        .contains("--incarnation"));
    args.extend(&scope[4..]);
    let listener = UnixListener::bind(&path)?;
    let daemon = thread::spawn(move || -> Result<Value> {
        let (mut wire, _) = listener.accept()?;
        let mut line = String::new();
        BufReader::new(&wire).read_line(&mut line)?;
        write_line(&mut wire, &json!({"error":"unavailable"}))?;
        Ok(serde_json::from_str(&line)?)
    });
    assert_eq!(cli(&args).unwrap_err().to_string(), "unavailable");
    assert_eq!(
        daemon.join().unwrap()?,
        json!({"method":"turn.incident","params":{"schema":"pomar.incident/v2",
            "venue":"v-1","seat":"demo","incarnation":"i-1","turn":"t-1"}})
    );
    fs::remove_dir_all(dir)
}

#[test]
fn turn_incidents_names_its_venue_and_pages() -> Result {
    let dir = env::temp_dir()
        .canonicalize()?
        .join(persistent::random("cli")?);
    owner::mkdir(&dir)?;
    let path = dir.join("s");
    let socket = path.to_str().unwrap();
    let mut args = vec!["turn", "incidents", "--socket", socket];
    // Refused before anything is dialled.
    assert!(cli(&args)
        .unwrap_err()
        .to_string()
        .contains("--venue-id"));
    args.extend(["--venue-id", "v-1"]);
    let listener = UnixListener::bind(&path)?;
    let daemon = thread::spawn(move || -> Result<Vec<Value>> {
        (0..2)
            .map(|_| {
                let (mut wire, _) = listener.accept()?;
                let mut line = String::new();
                BufReader::new(&wire).read_line(&mut line)?;
                write_line(&mut wire, &json!({"error":"unavailable"}))?;
                Ok(serde_json::from_str(&line)?)
            })
            .collect()
    });
    assert_eq!(cli(&args).unwrap_err().to_string(), "unavailable");
    args.extend(["--limit", "2", "--after", "t-9"]);
    assert_eq!(cli(&args).unwrap_err().to_string(), "unavailable");
    let sent = |params: Value| json!({"method":"turn.incidents","params":params});
    assert_eq!(
        daemon.join().unwrap()?,
        [
            sent(json!({"schema":"pomar.incident/v2","venue":"v-1","limit":100})),
            sent(json!({"schema":"pomar.incident/v2","venue":"v-1","limit":2,"after":"t-9"})),
        ]
    );
    fs::remove_dir_all(dir)
}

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
            | "timeout-ms" | "expect-seq" | "since" => json!(val.parse::<u64>().map_err(io::Error::other)?),
            "expect-id" => serde_json::from_str(val)?,
            _ => json!(val),
        };
        rest = more;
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

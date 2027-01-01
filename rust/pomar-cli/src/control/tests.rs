use super::*;
use std::os::unix::fs::PermissionsExt;

fn simulate(input: &[u8], params: Value, replies: &[u8]) -> Result<(&'static str, Vec<String>)> {
    let frames = wire::frames(input)?;
    let end = wire::End::parse(&params, &frames)?;
    let (local, peer) = UnixStream::pair()?;
    let count = frames.len();
    let replies = replies.to_vec();
    let server = thread::spawn(move || -> Result {
        let mut peer = BufReader::new(peer);
        for _ in 0..count {
            let mut line = String::new();
            assert!(peer.read_line(&mut line)? > 0);
        }
        for part in replies.chunks(7) {
            peer.get_mut().write_all(part)?;
        }
        Ok(())
    });
    let mut journal = Vec::new();
    let done = wire::exchange(
        local,
        &frames,
        end,
        Instant::now() + Duration::from_secs(2),
        &AtomicBool::new(false),
        std::sync::mpsc::sync_channel(1).1,
        &mut wire::Journal::new("test", &mut journal),
    );
    server.join().unwrap()?;
    let directions = wire::frames(&journal)?
        .iter()
        .map(|v| v["direction"].as_str().unwrap().to_owned())
        .collect();
    Ok((done?, directions))
}
#[test]
fn stream_result_and_error() -> Result {
    let (status, frames) = simulate(
        b"{}\n",
        json!({}),
        b"{\"type\":\"text\"}\n{\"type\":\"result\"}\n",
    )?;
    assert_eq!(status, "completed");
    assert_eq!(frames, ["out", "in", "in"]);
    assert_eq!(
        simulate(
            b"{}",
            json!({}),
            b"{\"type\":\"result\",\"is_error\":true}\n"
        )?
        .0,
        "failed"
    );
    Ok(())
}
fn completion(thread: &str, turn: &str) -> String {
    format!(
        "{}\n",
        json!({"method":"turn/completed","params":{"threadId":thread,"turn":{"id":turn,"status":"completed"}}})
    )
}
#[test]
fn acknowledgement_before_completion() -> Result {
    let selector = json!({"until_field":"method=turn/completed"});
    let input = b"{\"id\":1}\n{\"id\":2,\"method\":\"turn/start\",\"params\":{\"threadId\":\"t\"}}\n";
    let ack = "{\"id\":2,\"result\":{\"turn\":{\"id\":\"u\"}}}\n{\"method\":\"text\"}\n";
    let own = completion("t", "u");
    let (status, frames) = simulate(input, selector.clone(), format!("{ack}{own}").as_bytes())?;
    assert_eq!(status, "completed");
    assert_eq!(frames.len(), 5);
    // Another thread's or turn's completion does not end this one.
    let others = format!("{}{}", completion("other", "u"), completion("t", "other"));
    let (status, frames) = simulate(
        input,
        selector.clone(),
        format!("{ack}{others}{own}").as_bytes(),
    )?;
    assert_eq!(status, "completed");
    assert_eq!(frames.len(), 7);
    assert!(simulate(input, selector.clone(), format!("{ack}{others}").as_bytes()).is_err());
    // An answer cannot move the turn to another thread, and an id used twice
    // binds nothing.
    let moved = "{\"id\":2,\"result\":{\"turn\":{\"id\":\"u\"},\"reviewThreadId\":\"b\"}}\n";
    for thread in ["t", "b"] {
        let replies = format!("{moved}{}", completion(thread, "u"));
        assert!(simulate(input, selector.clone(), replies.as_bytes()).is_err());
    }
    let twice = b"{\"id\":2,\"method\":\"turn/start\",\"params\":{\"threadId\":\"t\"}}\n{\"id\":2,\"method\":\"turn/start\",\"params\":{\"threadId\":\"b\"}}\n";
    assert!(simulate(twice, selector.clone(), format!("{ack}{own}").as_bytes()).is_err());
    // A review runs on the thread it was given.
    let review = b"{\"id\":2,\"method\":\"review/start\",\"params\":{\"threadId\":\"t\"}}\n";
    let answer = "{\"id\":2,\"result\":{\"turn\":{\"id\":\"u\"},\"reviewThreadId\":\"t\"}}\n";
    let replies = format!("{answer}{own}");
    assert_eq!(
        simulate(review, selector.clone(), replies.as_bytes())?.0,
        "completed"
    );
    // Accepting the start ends nothing, under any selector.
    for params in [json!({}), json!({"expect_id":2}), selector.clone()] {
        assert!(simulate(input, params.clone(), ack.as_bytes()).is_err());
        let replies = format!("{ack}{own}");
        assert_eq!(
            simulate(input, params, replies.as_bytes())?.0,
            "completed"
        );
    }
    // A refused start fails the turn even if the selector names another id.
    let refusal = b"{\"id\":2,\"error\":{}}\n";
    assert_eq!(
        simulate(input, json!({"expect_id":9}), refusal)?.0,
        "refused"
    );
    assert_eq!(
        verdict(Ok("refused"), true),
        ("failed", Some("start_refused"))
    );
    assert_eq!(
        settle(Ok("refused"), None, false),
        ("failed", Some("start_refused"), Some("journal_sync"), true)
    );
    // Another request's error, or a second answer to the start, is not this
    // turn's failure.
    let unrelated = "{\"id\":9,\"error\":{}}\n{\"type\":\"error\"}\n";
    let replies = format!("{ack}{unrelated}{own}");
    assert_eq!(
        simulate(input, selector.clone(), replies.as_bytes())?.0,
        "completed"
    );
    let late = format!("{ack}{{\"id\":2,\"error\":{{}}}}\n");
    assert!(simulate(input, selector.clone(), late.as_bytes()).is_err());
    // A request that started no turn cannot claim one.
    assert_eq!(
        simulate(b"{\"id\":1}\n", selector, own.as_bytes())?.0,
        "unfinished"
    );
    Ok(())
}
#[test]
fn notification_and_typed_response() -> Result {
    let (_,frames)=simulate(b"{\"id\":1}",json!({"expect_id":"1"}),b"{\"method\":\"session/update\"}\n{\"id\":1,\"result\":{}}\n{\"jsonrpc\":\"2.0\",\"id\":\"1\",\"result\":null}\n")?;
    assert_eq!(frames.len(), 4);
    assert_eq!(
        simulate(b"{\"id\":2}", json!({}), b"{\"id\":2,\"error\":{}}\n")?.0,
        "failed"
    );
    Ok(())
}
#[test]
fn bounds_and_disconnect() {
    assert!(wire::frames(&vec![b'x'; rpc_call::MAX_LINE]).is_err());
    assert!(wire::frames(b"[]\n").is_err());
    assert!(simulate(b"{}", json!({}), b"partial").is_err());
    assert!(wire::End::parse(&json!({"expect_id":1,"until_field":"type=result"}), &[]).is_err());
}
#[test]
fn quiet_peer_deadline_and_cancel() -> Result {
    for cancel in [true, false] {
        let (a, _b) = UnixStream::pair()?;
        let result = wire::exchange(
            a,
            &[json!({})],
            wire::End::Id(json!(1)),
            Instant::now() + Duration::from_millis(25),
            &AtomicBool::new(cancel),
            std::sync::mpsc::sync_channel(1).1,
            &mut wire::Journal::new("test", &mut io::sink()),
        )?;
        assert_eq!(result, if cancel { "cancelled" } else { "timed_out" });
    }
    Ok(())
}

fn hub(home: PathBuf) -> Arc<Hub> {
    Arc::new(Hub {
        home,
        ttl: 1,
        max: 1,
        // A test of expiry asks for its own, shorter timeout_ms.
        deadline: HANG.as_millis() as u64,
        state: Mutex::new(State::default()),
        stopping: AtomicBool::new(false),
        test_rpc: Mutex::new(None),
        #[cfg(test)]
        test_unsynced_journal: AtomicBool::new(false),
        #[cfg(test)]
        test_unsynced_home: AtomicBool::new(false),
        test_snapshot_events: Default::default(),
    })
}
/// Only stops a hung test. A loaded machine can take several seconds to
/// answer, so no read limit here is part of what a test asserts.
const HANG: Duration = Duration::from_secs(60);
fn request(h: &Arc<Hub>, method: &str, p: Value) -> Result<BufReader<UnixStream>> {
    let (mut a, b) = UnixStream::pair()?;
    a.set_read_timeout(Some(HANG))?;
    let h = h.clone();
    thread::spawn(move || {
        let _ = connection(h, b);
    });
    write_line(&mut a, &json!({"method":method,"params":p}))?;
    Ok(BufReader::new(a))
}
fn next(r: &mut BufReader<UnixStream>) -> Result<Value> {
    let mut line = vec![];
    ensure(r.read_until(b'\n', &mut line)? > 0, "missing response")?;
    Ok(serde_json::from_slice(&line)?)
}
fn call(h: &Arc<Hub>, method: &str, p: Value) -> Result<Value> {
    next(&mut request(h, method, p)?)
}

const SENTINEL: &str = "PRIVATE-SENTINEL";
/// Starts a turn on the `test` seat through admission and the worker, and
/// returns it once the request has reached the returned peer.
fn admitted(h: &Arc<Hub>) -> Result<(Value, BufReader<UnixStream>)> {
    admitted_with(h, json!({"id":1,"method":"ask"}))
}
fn admitted_with(h: &Arc<Hub>, payload: Value) -> Result<(Value, BufReader<UnixStream>)> {
    let (local, peer) = UnixStream::pair()?;
    peer.set_read_timeout(Some(HANG))?;
    let mut peer = BufReader::new(peer);
    *h.test_rpc.lock().unwrap() = Some(local);
    let turn = call(h, "turn.start", json!({"seat":"test","payload":payload}))?;
    assert_eq!(turn["status"], "running", "{turn}");
    assert_eq!(next(&mut peer)?, payload);
    Ok((json!({"turn_id":turn["turn_id"]}), peer))
}
/// A reconnecting watcher, status and wait must report the same failure, the
/// incarnation must stay refused, and no structured receipt may carry output.
fn assert_failed(h: &Arc<Hub>, query: &Value, reason: &str, seq: u64) -> Result {
    let mut stream = request(h, "turn.subscribe", query.clone())?;
    let mut terminal = loop {
        let frame = next(&mut stream)?;
        if frame["event"] != "turn.delta" {
            break frame;
        }
    };
    assert_eq!(terminal["event"], "turn.failed", "{terminal}");
    assert_eq!(terminal["reason"], reason, "{terminal}");
    assert_eq!(terminal["seq"], seq, "{terminal}");
    assert!(terminal.get("teardown").is_none(), "{terminal}");
    assert!(!terminal.to_string().contains(SENTINEL));
    terminal.as_object_mut().unwrap().remove("event");
    for method in ["turn.status", "turn.wait"] {
        assert_eq!(call(h, method, query.clone())?, terminal, "{method}");
    }
    assert!(!fs::read_to_string(h.home.join("index"))?.contains(SENTINEL));
    Ok(())
}
fn refusal(h: &Arc<Hub>) -> Result<Value> {
    Ok(call(h, "turn.start", json!({"seat":"test","payload":{}}))?["error"].take())
}
fn failed_exchanges(h: &Arc<Hub>) -> Result {
    for (output, reason, seq) in [
        // Cut off mid-frame: nothing of it reaches the journal.
        (format!("{{\"a\":\"{SENTINEL}"), "peer_eof", 2),
        (format!("{SENTINEL}\n"), "invalid_frame", 2),
        (
            format!("{{\"id\":1,\"error\":{{\"message\":\"{SENTINEL}\"}}}}\n"),
            "provider_error",
            3,
        ),
    ] {
        let (query, mut peer) = admitted(h)?;
        peer.get_mut().write_all(output.as_bytes())?;
        drop(peer);
        assert_eq!(call(h, "turn.wait", query.clone())?["reason"], reason);
        // The provider's own failure is a clean end of the exchange, so only
        // the other causes leave the incarnation refused.
        let clean = reason == "provider_error";
        let check = |h: &Arc<Hub>| -> Result {
            assert_failed(h, &query, reason, seq)?;
            if clean {
                assert!(h.state.lock().unwrap().blocked.is_empty());
            } else {
                assert_eq!(refusal(h)?, "restart interrupted incarnation");
            }
            Ok(())
        };
        check(h)?;
        let restarted = hub(h.home.clone());
        restarted.restore(&seats()?)?;
        check(&restarted)?;
        h.state.lock().unwrap().blocked.clear();
    }
    Ok(())
}
/// Every retained incident is listed once, in pages, under a scope that
/// `turn.incident` answers.
fn incidents_are_listed_in_pages(h: &Arc<Hub>) -> Result {
    let venue = crate::read(&h.home.parent().unwrap().join("venue.json"))?["venue_id"].clone();
    let ask = json!({"schema":"pomar.incident/v2","venue":venue,"limit":256});
    let all = call(h, "turn.incidents", ask.clone())?;
    let rows = all["incidents"].as_array().unwrap().clone();
    assert!(rows.len() > 2 && all.get("next").is_none(), "{all}");
    let (mut paged, mut page) = (vec![], ask.clone());
    page["limit"] = json!(2);
    loop {
        let answer = call(h, "turn.incidents", page.clone())?;
        assert_eq!(answer["coverage"], all["coverage"]);
        paged.extend(answer["incidents"].as_array().unwrap().clone());
        match answer.get("next") {
            Some(next) => page["after"] = next.clone(),
            None => break,
        }
    }
    assert_eq!(paged, rows);
    for row in &rows {
        let mut scope = row.clone();
        scope["schema"] = json!("pomar.incident/v2");
        scope["venue"] = venue.clone();
        let seen = call(h, "turn.incident", scope)?;
        assert!(seen.get("events").is_some() || seen["error"] == "unavailable", "{seen}");
    }
    for (key, value) in [
        ("limit", json!(0)),
        ("limit", json!(257)),
        ("limit", json!("2")),
        ("venue", json!("v-0000000000000000")),
        ("after", json!("t-gone")),
        ("after", Value::Null),
        ("seat", json!("test")),
    ] {
        let mut bad = ask.clone();
        bad[key] = value;
        assert_eq!(call(h, "turn.incidents", bad)?["error"], "unavailable", "{key}");
    }
    Ok(())
}
/// The incident of a finished turn reads the same from a restarted daemon, and
/// only under its whole scope.
fn incident_outlives_a_restart(h: &Arc<Hub>) -> Result {
    let venue = crate::read(&h.home.parent().unwrap().join("venue.json"))?["venue_id"].clone();
    let prompt = json!({"id":1,"method":"session/prompt"});
    let codex = json!({"id":1,"method":"turn/start","params":{"threadId":"t"}});
    let claude = json!({"type":"user"});
    let finished = "{\"id\":1,\"result\":{\"turn\":{\"id\":\"u\"}}}\n{\"method\":\"turn/completed\",\"params\":{\"threadId\":\"t\",\"turn\":{\"id\":\"u\",\"status\":\"completed\"}}}\n";
    for (payload, output, kind) in [
        (
            &prompt,
            "{\"id\":1,\"result\":{\"stopReason\":\"end_turn\"}}\n",
            Some("completed"),
        ),
        (&prompt, "{\"id\":1,\"error\":{}}\n", Some("failed")),
        (&codex, finished, Some("completed")),
        (&claude, "{\"type\":\"result\"}\n", Some("completed")),
        // A reply the selector matches is not a provider's turn ending.
        (
            &json!({"id":1,"method":"ask"}),
            "{\"id\":1,\"result\":{}}\n",
            None,
        ),
        (&prompt, "", None),
    ] {
        let (query, mut peer) = admitted_with(h, payload.clone())?;
        peer.get_mut().write_all(output.as_bytes())?;
        drop(peer);
        let turn = call(h, "turn.wait", query)?;
        let scope = json!({"schema":"pomar.incident/v2","venue":venue,"seat":"test",
            "incarnation":turn["incarnation"],"turn":turn["turn_id"]});
        let seen = call(h, "turn.incident", scope.clone())?;
        let events = seen["events"].as_array().unwrap();
        // The request is frame 1; each reply is a saved inbound frame.
        let replies = output.matches('\n').count();
        let expected: Vec<&str> = ["start"]
            .into_iter()
            .chain((replies > 0).then_some("frame"))
            .chain(kind)
            .collect();
        assert!(events.iter().map(|e| &e["kind"]).eq(expected.iter()), "{seen}");
        assert_eq!(seen["cursor"], 1 + replies + usize::from(kind.is_some()));
        if replies > 0 {
            assert_eq!(events[1]["frame"], 1 + replies, "{seen}");
            assert_eq!(events[1]["seq"], 1 + replies, "{seen}");
        }
        let restarted = hub(h.home.clone());
        restarted.restore(&seats()?)?;
        assert_eq!(call(&restarted, "turn.incident", scope.clone())?, seen);
        for key in ["schema", "venue", "seat", "incarnation", "turn"] {
            let mut other = scope.clone();
            other[key] = json!("other");
            let answer = call(&restarted, "turn.incident", other)?;
            assert_eq!(answer["error"], "unavailable", "{key}");
        }
        h.state.lock().unwrap().blocked.clear();
    }
    // A daemon that dies between saving a turn's ending and recording it cannot
    // tell what it missed: the interrupted turn is unavailable.
    let (query, mut peer) = admitted(h)?;
    write_line(peer.get_mut(), &json!({"method":"progress"}))?;
    let mut stream = request(h, "turn.subscribe", query.clone())?;
    assert_eq!(next(&mut stream)?["seq"], 1);
    assert_eq!(next(&mut stream)?["seq"], 2);
    let running = call(h, "turn.status", query.clone())?;
    let scope = json!({"schema":"pomar.incident/v2","venue":venue,"seat":"test",
        "incarnation":running["incarnation"],"turn":running["turn_id"]});
    // While it runs, the saved frame is not in the record: no snapshot.
    assert_eq!(call(h, "turn.incident", scope.clone())?["error"], "unavailable");
    // The ending reaches the journal and is synced while the index still says
    // running: the state a daemon dying there leaves behind.
    let mut journal = File::options().append(true).open(h.journal(&running)?)?;
    journal.write_all(b"{\"seq\":3,\"direction\":\"in\",\"data\":{\"id\":1,\"result\":{}}}\n")?;
    journal.sync_all()?;
    let index = fs::read_to_string(h.home.join("index"))?;
    assert!(index.contains("\"running\""));
    for _ in 0..2 {
        let restarted = hub(h.home.clone());
        restarted.restore(&seats()?)?;
        let answer = call(&restarted, "turn.incident", scope.clone())?;
        assert_eq!(answer["error"], "unavailable", "{answer}");
    }
    drop(peer);
    call(h, "turn.wait", query)?;
    h.state.lock().unwrap().blocked.clear();
    Ok(())
}
/// Ends a turn on a seat of its own, without a worker.
fn finish_directly(
    h: &Arc<Hub>,
    id: &str,
    ended: &'static str,
    cancel: bool,
) -> Result<Value> {
    {
        let mut s = h.state.lock().unwrap();
        s.enter(id)?;
        s.turns.push_back(json!({"turn_id":id,"seat":id,"incarnation":"i-1","key_hash":null,"status":"running","seq":0,"incident":["start"]}));
        if cancel {
            s.cancels
                .insert(id.into(), Arc::new(AtomicBool::new(true)));
        }
    }
    let cause = (
        (ended == "failed").then_some("provider_error"),
        None,
        matches!(ended, "completed" | "failed").then_some(true),
    );
    h.finish(id, id, "i-1", ended, cause, 0, Instant::now(), false, None);
    let venue = crate::read(&h.home.parent().unwrap().join("venue.json"))?["venue_id"].clone();
    Ok(json!({"schema":"pomar.incident/v2","venue":venue,"seat":id,"incarnation":"i-1","turn":id}))
}
fn incident_keeps_the_first_durable_fact(h: &Arc<Hub>) -> Result {
    // The provider finishing first, and the cancel being seen first. The stop
    // of these made-up seats cannot be confirmed.
    for (id, ended, kinds) in [
        ("late-cancel", "completed", ["start", "completed", "unconfirmed"]),
        ("late-cancel-failed", "failed", ["start", "failed", "unconfirmed"]),
        ("early-cancel", "cancelled", ["start", "unconfirmed", "cancelled"]),
    ] {
        let one = hub(h.home.clone());
        let scope = finish_directly(&one, id, ended, true)?;
        let restarted = hub(h.home.clone());
        restarted.restore(&seats()?)?;
        for reader in [&one, &restarted] {
            let seen = reader.incident(&scope)?;
            let events = seen["events"].as_array().unwrap();
            assert!(events.iter().map(|e| &e["kind"]).eq(kinds.iter()), "{seen}");
            let turn = call(reader, "turn.status", json!({"turn_id":id}))?;
            assert_eq!(turn["status"], ended);
            assert_eq!(turn["teardown"], "uncertain");
        }
        let s = one.state.lock().unwrap();
        assert!(s.events.iter().any(|e| e["type"] == format!("turn.{ended}").as_str()
            || e["event"] == format!("turn.{ended}").as_str()));
    }
    // Idle is claimed for a clean ending only.
    for (id, ended, ambiguous, harness) in [
        ("clean-end", "completed", false, "harness.idle"),
        ("lost-end", "failed", true, "harness.state_unknown"),
    ] {
        let one = hub(h.home.clone());
        {
            let mut s = one.state.lock().unwrap();
            s.enter(id)?;
            s.turns.push_back(json!({"turn_id":id,"seat":id,"incarnation":"i-1","status":"running","seq":0}));
        }
        one.finish(id, id, "i-1", ended, (None, None, None), 0, Instant::now(), ambiguous, None);
        assert_eq!(one.state.lock().unwrap().events.back().unwrap()["event"], harness);
    }
    // An index that cannot be written or replaced: nothing uncommitted is served.
    let index = h.home.join("index");
    let durable = fs::read(&index)?;
    for (id, temporary) in [("no-temporary", true), ("no-rename", false)] {
        if temporary {
            fs::set_permissions(&h.home, fs::Permissions::from_mode(0o500))?;
        } else {
            fs::remove_file(&index)?;
            owner::mkdir(&index)?;
            owner::mkdir(&index.join("occupied"))?;
        }
        let one = hub(h.home.clone());
        let scope = finish_directly(&one, id, "completed", false);
        fs::set_permissions(&h.home, fs::Permissions::from_mode(0o700))?;
        let scope = scope?;
        assert!(one.stopping.load(Ordering::Acquire), "{id}");
        assert!(one.incident(&scope).is_err());
        if !temporary {
            fs::remove_dir_all(&index)?;
            fs::write(&index, &durable)?;
            fs::set_permissions(&index, fs::Permissions::from_mode(0o600))?;
        }
        let restarted = hub(h.home.clone());
        restarted.restore(&seats()?)?;
        assert!(restarted.incident(&scope).is_err());
    }
    // An event whose index write failed is not served, even by a daemon that
    // carries on; the next good write makes it durable and serves it.
    let one = hub(h.home.clone());
    one.restore(&seats()?)?;
    let back = one.state.lock().unwrap().events.back().cloned();
    let committed = back.and_then(|e| e["seq"].as_u64()).unwrap_or(0);
    one.test_unsynced_home.store(true, Ordering::Release);
    {
        let mut s = one.state.lock().unwrap();
        s.event("seat.up", "unwritten", &json!("i-1"), &Value::Null);
        assert!(one.persist(&s).is_err());
    }
    let mut stream = request(&one, "events.subscribe", json!({"since":committed}))?;
    stream.get_ref().set_read_timeout(Some(Duration::from_millis(400)))?;
    assert!(next(&mut stream).is_err(), "served an unwritten event");
    // Nor is a snapshot taken of state that may not survive.
    assert_eq!(call(&one, "events.snapshot", json!({}))?["error"], "unavailable");
    one.test_unsynced_home.store(false, Ordering::Release);
    one.persist(&one.state.lock().unwrap())?;
    stream.get_ref().set_read_timeout(Some(Duration::from_secs(5)))?;
    assert_eq!(next(&mut stream)?["seq"], committed + 1);
    // Unsent events that push every sent one out of the ring expire an older
    // cursor at once, although there is nothing yet to send it.
    let sent = committed + 1;
    one.test_unsynced_home.store(true, Ordering::Release);
    {
        let mut s = one.state.lock().unwrap();
        for _ in 0..=MAX_EVENTS {
            s.event("seat.up", "unwritten", &json!("i-1"), &Value::Null);
        }
        assert!(one.persist(&s).is_err());
    }
    let mut late = request(&one, "events.subscribe", json!({"since":sent}))?;
    late.get_ref().set_read_timeout(Some(Duration::from_secs(5)))?;
    assert_eq!(next(&mut late)?["error"], "event history expired");
    // A resume from zero, as a fresh venue's snapshot gives, is held to the
    // same rule; a call naming no generation still reads what is kept.
    let generation = one.state.lock().unwrap().generation.clone();
    let resume = json!({"since":0,"venue":one.venue_id(),"generation":generation});
    let mut zero = request(&one, "events.subscribe", resume)?;
    zero.get_ref().set_read_timeout(Some(Duration::from_secs(5)))?;
    assert_eq!(next(&mut zero)?["error"], "event history expired");
    one.test_unsynced_home.store(false, Ordering::Release);
    one.stopping.store(true, Ordering::Release);
    // A completion that could not be committed reads running again, and still
    // has its output age.
    let unkept = hub(h.home.clone());
    unkept.test_unsynced_home.store(true, Ordering::Release);
    let heard = wire::Heard::new(Mutex::new(Instant::now()));
    unkept.state.lock().unwrap().heard.insert("unkept".into(), heard);
    finish_directly(&unkept, "unkept", "completed", false)?;
    let status = call(&unkept, "turn.status", json!({"turn_id":"unkept"}))?;
    assert_eq!(status["status"], "running", "{status}");
    assert!(status["last_output_age_ms"].is_u64(), "{status}");
    // Nor is any other ending published: a restart would report it failed.
    for ended in ["failed", "cancelled", "timed_out"] {
        let unkept = hub(h.home.clone());
        unkept.test_unsynced_home.store(true, Ordering::Release);
        // A teardown has a result to withhold too. A cancel seen first would
        // turn a timeout into a cancellation.
        let scope = finish_directly(&unkept, ended, ended, ended != "timed_out")?;
        let status = call(&unkept, "turn.status", json!({"turn_id":ended}))?;
        assert_eq!(status["status"], "running", "{status}");
        for ending in ["reason", "teardown", "duration_ms"] {
            assert!(status.get(ending).is_none(), "{status}");
        }
        assert_eq!(status["seq"], 0, "{status}");
        assert!(unkept.incident(&scope).is_err());
        let s = unkept.state.lock().unwrap();
        let published = format!("turn.{ended}");
        assert!(!s.events.iter().any(|e| e["turn_id"] == ended && e["event"] == published.as_str()));
    }
    // A directory that cannot be synced is as uncommitted as the rest.
    let one = hub(h.home.clone());
    one.test_unsynced_home.store(true, Ordering::Release);
    let scope = finish_directly(&one, "no-directory-sync", "completed", false)?;
    assert!(one.stopping.load(Ordering::Acquire));
    assert!(one.incident(&scope).is_err());
    // No reader is told it completed.
    let query = json!({"turn_id":"no-directory-sync"});
    assert_ne!(call(&one, "turn.status", query.clone())?["status"], "completed");
    let waited = call(&one, "turn.wait", query)?;
    assert_eq!(waited, json!({"error":"daemon stopping"}));
    {
        let s = one.state.lock().unwrap();
        assert!(!s.events.iter().any(|e| e["turn_id"] == "no-directory-sync" && e["event"] == "turn.completed"));
        assert!(!s.incidents.snapshot().to_string().contains("no-directory-sync"));
    }
    // The index was replaced before its sync failed, and nothing corrects it.
    // A daemon that still cannot sync does not start; one that can has made the
    // completion durable before it serves it.
    let stuck = hub(h.home.clone());
    stuck.test_unsynced_home.store(true, Ordering::Release);
    assert!(stuck.restore(&seats()?).is_err());
    let restarted = hub(h.home.clone());
    restarted.restore(&seats()?)?;
    assert_eq!(restarted.state.lock().unwrap().find("no-directory-sync")?["status"], "completed");
    // Real exchanges: only an ending that says the turn is over reads idle.
    for (stop, harness) in [
        ("result\":{\"stopReason\":\"end_turn\"}", "harness.idle"),
        ("result\":{\"stopReason\":\"cancelled\"}", "harness.state_unknown"),
        ("result\":{}", "harness.state_unknown"),
        ("error\":{}", "harness.idle"),
    ] {
        let one = hub(h.home.clone());
        let (query, mut peer) = admitted_with(&one, json!({"id":1,"method":"session/prompt"}))?;
        peer.get_mut()
            .write_all(format!("{{\"id\":1,\"{stop}}}\n").as_bytes())?;
        call(&one, "turn.wait", query)?;
        let s = one.state.lock().unwrap();
        assert_eq!(s.events.back().unwrap()["event"], harness, "{stop}");
    }
    // A request is announced by frame, and closed by its written reply or,
    // without one, by the turn's end. Its id is never published.
    for answer in [true, false] {
        let one = hub(h.home.clone());
        one.restore(&seats()?)?;
        let since = one.state.lock().unwrap().durable.get();
        let (query, mut peer) = admitted_with(&one, json!({"id":1,"method":"session/prompt"}))?;
        write_line(peer.get_mut(), &json!({"id":"ask-PRIVATE","method":"session/request_permission"}))?;
        let mut events = request(&one, "events.subscribe", json!({"since":since}))?;
        let mut prompt = |kind: &str| -> Result<Value> {
            loop {
                let e = next(&mut events)?;
                assert!(!e.to_string().contains("PRIVATE"), "{e}");
                if e["event"] == kind {
                    return Ok(e);
                }
            }
        };
        let waiting = prompt("harness.prompt_waiting")?;
        let now = call(&one, "events.snapshot", json!({}))?;
        assert_eq!(now["turns"][0]["prompts"], json!([{"frame":waiting["frame"],"writing":false}]), "{now}");
        assert!(call(&one, "turn.status", query.clone())?.get("prompts").is_none());
        if answer {
            let reply = json!({"turn_id":query["turn_id"],"payload":{"id":"ask-PRIVATE","result":{}}});
            call(&one, "turn.reply", reply)?;
            assert_eq!(prompt("harness.prompt_reply_written")?["frame"], waiting["frame"]);
        }
        peer.get_mut().write_all(b"{\"id\":1,\"result\":{\"stopReason\":\"end_turn\"}}\n")?;
        call(&one, "turn.wait", query)?;
        let kinds: Vec<_> = one.state.lock().unwrap().events.iter()
            .filter(|e| e["seq"].as_u64() > waiting["seq"].as_u64())
            .map(|e| (e["event"].clone(), e["unknown"].clone()))
            .collect();
        let closed = kinds.iter().find(|(k, _)| k == "harness.prompt_closed");
        assert_eq!(closed.map(|c| c.1.clone()), (!answer).then(|| json!(false)), "{kinds:?}");
        one.stopping.store(true, Ordering::Release);
    }
    // A reply counts when its own frame is out, so a harness that reuses its
    // id while the batch is still going has a new request. One that a later
    // frame of the batch names may already be answered.
    for again in [false, true] {
        let one = hub(h.home.clone());
        let (query, mut peer) = admitted_with(&one, json!({"id":1,"method":"session/prompt"}))?;
        let ask = json!({"id":"re","method":"session/request_permission"});
        write_line(peer.get_mut(), &ask)?;
        let open = || -> Result<Value> {
            let s = one.state.lock().unwrap();
            Ok(s.find(query["turn_id"].as_str().unwrap())?["prompts"].clone())
        };
        while open()?.as_array().is_none_or(Vec::is_empty) {
            thread::sleep(Duration::from_millis(10));
        }
        let first = open()?[0]["frame"].clone();
        // Too large for the socket buffer: the batch waits for the peer.
        let mut frames = vec![
            json!({"id":"re","result":{}}),
            json!({"method":"note","params":"x".repeat(200 * 1024)}),
        ];
        if again {
            frames.push(json!({"id":"re","result":{}}));
        }
        let mut reply = request(&one, "turn.reply", json!({"turn_id":query["turn_id"],"payload":frames}))?;
        assert_eq!(next(&mut peer)?, frames[0]);
        write_line(peer.get_mut(), &ask)?;
        let since = Instant::now();
        while open()?[0]["frame"] == first || open()?[0]["writing"] != again {
            assert!(since.elapsed() < HANG, "{}", open()?);
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(open()?.as_array().map(Vec::len), Some(1));
        for frame in &frames[1..] {
            assert_eq!(next(&mut peer)?, *frame);
        }
        next(&mut reply)?;
        assert_eq!(open()?.as_array().map(Vec::len), Some(usize::from(!again)));
        peer.get_mut().write_all(b"{\"id\":1,\"result\":{\"stopReason\":\"end_turn\"}}\n")?;
        call(&one, "turn.wait", query.clone())?;
        let seen: Vec<_> = one.state.lock().unwrap().events.iter()
            .filter(|e| e["turn_id"] == query["turn_id"] && e["event"].as_str().unwrap().starts_with("harness.prompt_"))
            .map(|e| (e["event"].as_str().unwrap().to_string(), e["unknown"].clone()))
            .collect();
        let last = match again {
            true => ("harness.prompt_reply_written".to_string(), Value::Null),
            false => ("harness.prompt_closed".to_string(), json!(false)),
        };
        assert_eq!(seen.len(), 4, "{seen:?}");
        assert_eq!(seen[1].0, "harness.prompt_reply_written");
        assert_eq!(seen[3], last);
    }
    // One reply to an id that two requests share answers neither for certain.
    let one = hub(h.home.clone());
    let (query, mut peer) = admitted_with(&one, json!({"id":1,"method":"session/prompt"}))?;
    for _ in 0..2 {
        write_line(peer.get_mut(), &json!({"id":"twice","method":"session/request_permission"}))?;
    }
    let open = || -> Result<Value> {
        let s = one.state.lock().unwrap();
        Ok(s.find(query["turn_id"].as_str().unwrap())?["prompts"].clone())
    };
    while open()?.as_array().is_none_or(|p| p.len() < 2) {
        thread::sleep(Duration::from_millis(10));
    }
    let reply = json!({"turn_id":query["turn_id"],"payload":{"id":"twice","result":{}}});
    call(&one, "turn.reply", reply)?;
    let left = open()?;
    assert!(left.as_array().unwrap().iter().all(|p| p["writing"] == true) && left[1].is_object(), "{left}");
    peer.get_mut().write_all(b"{\"id\":1,\"result\":{\"stopReason\":\"end_turn\"}}\n")?;
    call(&one, "turn.wait", query.clone())?;
    let seen: Vec<_> = one.state.lock().unwrap().events.iter()
        .filter(|e| e["turn_id"] == query["turn_id"] && e["event"].as_str().unwrap().starts_with("harness.prompt_"))
        .map(|e| (e["event"].clone(), e["unknown"].clone()))
        .collect();
    let unknown = (json!("harness.prompt_closed"), json!(true));
    assert_eq!(seen[2..], [unknown.clone(), unknown], "{seen:?}");
    // Past the limit a request is not tracked, and since it may share an id,
    // no later reply is reported as an answer.
    let one = hub(h.home.clone());
    let (query, mut peer) = admitted_with(&one, json!({"id":1,"method":"session/prompt"}))?;
    for n in 0..PROMPTS + 8 {
        write_line(peer.get_mut(), &json!({"id":n,"method":"session/request_permission"}))?;
    }
    // Replying once every request is in the journal.
    let mut frames = request(&one, "turn.subscribe", query.clone())?;
    for _ in 0..PROMPTS + 9 {
        next(&mut frames)?;
    }
    let reply = json!({"turn_id":query["turn_id"],"payload":{"id":0,"result":{}}});
    call(&one, "turn.reply", reply)?;
    {
        let s = one.state.lock().unwrap();
        let turn = s.find(query["turn_id"].as_str().unwrap())?;
        assert_eq!(turn["prompts"].as_array().map(Vec::len), Some(PROMPTS));
        assert!(!s.events.iter()
            .any(|e| e["turn_id"] == query["turn_id"] && e["event"] == "harness.prompt_reply_written"));
    }
    peer.get_mut().write_all(b"{\"id\":1,\"result\":{\"stopReason\":\"end_turn\"}}\n")?;
    call(&one, "turn.wait", query)?;
    // A reply is recorded as pending before it is written; one that cannot be
    // recorded is refused, and never reaches the harness.
    let one = hub(h.home.clone());
    let (query, mut peer) = admitted_with(&one, json!({"id":1,"method":"session/prompt"}))?;
    write_line(peer.get_mut(), &json!({"id":"ask","method":"session/request_permission"}))?;
    while one.state.lock().unwrap().find(query["turn_id"].as_str().unwrap())?["prompts"].as_array().is_none() {
        thread::sleep(Duration::from_millis(10));
    }
    one.test_unsynced_home.store(true, Ordering::Release);
    let reply = json!({"turn_id":query["turn_id"],"payload":{"id":"ask","result":{}}});
    assert_eq!(call(&one, "turn.reply", reply)?["error"], "directory sync");
    peer.get_ref().set_read_timeout(Some(Duration::from_millis(400)))?;
    assert!(next(&mut peer).is_err(), "an unrecorded reply was written");
    // Let the worker end before the next turn takes the seat.
    peer.get_mut().write_all(b"{\"id\":1,\"result\":{\"stopReason\":\"end_turn\"}}\n")?;
    while !one.state.lock().unwrap().busy.is_empty() {
        thread::sleep(Duration::from_millis(10));
    }
    // A turn keeps its output age for as long as it reads running, teardown
    // included. Holding the venue keeps the teardown waiting.
    let one = hub(h.home.clone());
    let (query, _peer) = admitted_with(&one, json!({"id":1,"method":"session/prompt"}))?;
    let venue = persistent::open()?;
    // Cancel answers only once the turn ends, so it is read afterwards.
    let mut cancel = request(&one, "turn.cancel", query.clone())?;
    thread::sleep(Duration::from_millis(500));
    let status = call(&one, "turn.status", query.clone())?;
    assert_eq!(status["status"], "running", "{status}");
    assert!(status["last_output_age_ms"].is_u64(), "{status}");
    // There is no machine to stop, so let the teardown find none.
    let row = persistent::current(&venue, "test")?.1;
    let mut stopped = row.clone();
    stopped["phase"] = json!("stopped");
    venue.put(&stopped)?;
    drop(venue);
    next(&mut cancel)?;
    persistent::open()?.put(&row)?;
    let status = call(&one, "turn.status", query)?;
    assert!(status.get("last_output_age_ms").is_none(), "{status}");
    // An ending seen but not synced to the journal is lost, not still to come.
    let one = hub(h.home.clone());
    one.test_unsynced_journal.store(true, Ordering::Release);
    let venue = crate::read(&h.home.parent().unwrap().join("venue.json"))?["venue_id"].clone();
    for reply in ["result\":{\"stopReason\":\"end_turn\"}", "error\":{}"] {
        let (query, mut peer) = admitted_with(&one, json!({"id":1,"method":"session/prompt"}))?;
        peer.get_mut()
            .write_all(format!("{{\"id\":1,\"{reply}}}\n").as_bytes())?;
        drop(peer);
        let turn = call(&one, "turn.wait", query)?;
        assert_eq!(turn["status"], "failed");
        let scope = json!({"schema":"pomar.incident/v2","venue":venue,"seat":"test",
            "incarnation":turn["incarnation"],"turn":turn["turn_id"]});
        assert!(one.incident(&scope).is_err(), "{turn}");
        let restarted = hub(h.home.clone());
        restarted.restore(&seats()?)?;
        assert!(restarted.incident(&scope).is_err());
        one.state.lock().unwrap().blocked.clear();
    }
    Ok(())
}
fn incident_outlives_the_turn_history(h: &Arc<Hub>) -> Result {
    let one = hub(h.home.clone());
    let scope = finish_directly(&one, "rotated-out", "completed", false)?;
    let seen = one.incident(&scope)?;
    {
        let mut s = one.state.lock().unwrap();
        s.turns.retain(|t| t["turn_id"] != "rotated-out");
        one.persist(&s)?;
    }
    let restarted = hub(h.home.clone());
    restarted.restore(&seats()?)?;
    assert!(restarted.state.lock().unwrap().find("rotated-out").is_err());
    assert_eq!(restarted.incident(&scope)?, seen);
    assert_eq!(
        call(&restarted, "daemon.status", json!({}))?["incident_coverage"],
        "complete"
    );
    // An index written before the store cannot vouch for its coverage, also
    // after the next restart.
    let index = h.home.join("index");
    let confirmed = finish_directly(&one, "confirmed-before", "completed", false)?;
    let unconfirmed = finish_directly(&one, "unconfirmed-before", "completed", true)?;
    let mut doc: Value = serde_json::from_slice(&fs::read(&index)?)?;
    doc.as_object_mut().unwrap().remove("incidents");
    fs::write(&index, serde_json::to_vec(&doc)?)?;
    for _ in 0..2 {
        let upgraded = hub(h.home.clone());
        upgraded.restore(&seats()?)?;
        assert!(upgraded.incident(&confirmed).is_err());
        assert!(upgraded.incident(&unconfirmed).is_ok());
        let status = call(&upgraded, "daemon.status", json!({}))?;
        assert_eq!(status["incident_coverage"], "incomplete");
    }
    // An unconfirmed stop is retained even when the ending was lost, so there is
    // no history to show. So is one from before the store.
    let lossy = hub(h.home.clone());
    {
        let mut s = lossy.state.lock().unwrap();
        s.enter("lost")?;
        s.turns.push_back(json!({"turn_id":"lost","seat":"lost","incarnation":"i-1","key_hash":null,"status":"running","seq":0,"incident":["start"]}));
        s.cancels
            .insert("lost".into(), Arc::new(AtomicBool::new(true)));
    }
    let cause = (None, None, Some(false));
    let now = Instant::now();
    lossy.finish(
        "lost",
        "lost",
        "i-1",
        "completed",
        cause,
        0,
        now,
        false,
        None,
    );
    let venue = crate::read(&h.home.parent().unwrap().join("venue.json"))?["venue_id"].clone();
    let scope = json!({"schema":"pomar.incident/v2","venue":venue,"seat":"lost","incarnation":"i-1","turn":"lost"});
    for migrate in [false, true] {
        if migrate {
            let mut doc: Value = serde_json::from_slice(&fs::read(&index)?)?;
            doc.as_object_mut().unwrap().remove("incidents");
            fs::write(&index, serde_json::to_vec(&doc)?)?;
        }
        let reopened = hub(h.home.clone());
        reopened.restore(&seats()?)?;
        assert!(reopened.incident(&scope).is_err());
        let s = reopened.state.lock().unwrap();
        let kept = s
            .incidents
            .find(&scope, u64::MAX)
            .expect("unconfirmed stop");
        assert_eq!(kept["teardown"], "uncertain");
    }
    // Unconfirmed records that fill the store close admission.
    let full = hub(h.home.clone());
    {
        let mut s = full.state.lock().unwrap();
        let mut id = 0;
        // Room for one more turn, which another start has already claimed.
        while s.incidents.has_room(1) {
            let t = json!({"turn_id":format!("t-{id}"),"seat":"s","incarnation":"i-a","teardown":"uncertain","incident":["start","unconfirmed"]});
            s.incidents.add(&t, 0);
            id += 1;
        }
    }
    full.state
        .lock()
        .unwrap()
        .starting
        .insert("other".into(), Value::Null);
    // Refused before the seat is so much as looked up, let alone woken.
    let asleep = json!({"seat":"asleep","payload":{},"auto_wake":true});
    assert_eq!(
        call(&full, "turn.start", asleep)?["error"],
        "incident retention limit"
    );
    Ok(())
}
fn a_restart_during_a_turn_leaves_coverage_unknown(h: &Arc<Hub>) -> Result {
    let index = h.home.join("index");
    let durable = fs::read(&index)?;
    let coverage = |h: &Arc<Hub>| -> Result<Value> {
        h.restore(&seats()?)?;
        Ok(call(h, "daemon.status", json!({}))?["incident_coverage"].take())
    };
    let one = hub(h.home.clone());
    one.persist(&State::default())?;
    assert_eq!(coverage(&hub(h.home.clone()))?, "complete");
    let mut s = State::default();
    s.turns.push_back(json!({"turn_id":"cut","seat":"cut","incarnation":"i-1","key_hash":null,"status":"running","seq":0,"incident":["start"]}));
    one.persist(&s)?;
    assert_eq!(coverage(&hub(h.home.clone()))?, "incomplete");
    // It stays so once the turn has left the history.
    let later = hub(h.home.clone());
    later.restore(&seats()?)?;
    {
        let mut s = later.state.lock().unwrap();
        s.turns.clear();
        later.persist(&s)?;
    }
    assert_eq!(coverage(&hub(h.home.clone()))?, "incomplete");
    fs::write(&index, durable)?;
    Ok(())
}
/// A connection lost while the owner lives says nothing of the machine. Lost
/// with the owner, leaving the seat uncertain, it records an unconfirmed stop.
fn machine_loss_is_unconfirmed(h: &Arc<Hub>, d: &Path, row: &Value, lock: &File) -> Result {
    let dir = d.parent().unwrap();
    let inc = row["incarnation"].as_str().unwrap();
    let venue = crate::read(&h.home.parent().unwrap().join("venue.json"))?["venue_id"].clone();
    File::create_new(dir.join(format!("claimed-{inc}")))?;
    // A held venue does not stretch the watch: an owner that dies during it,
    // while it cannot look, is not reported.
    persistent::open()?.put(row)?;
    let venue_held = persistent::open()?;
    let watched = inc.to_owned();
    let watch = thread::spawn(move || machine_uncertain("test", &watched));
    thread::sleep(Duration::from_millis(50));
    assert!(!watch.is_finished(), "the watch ended before the owner died");
    lock.unlock()?;
    thread::sleep(Duration::from_millis(800));
    assert!(watch.is_finished(), "the watch waited for the venue");
    assert_eq!(watch.join().unwrap(), None);
    drop(venue_held);
    assert_eq!(machine_uncertain("test", inc), Some(true));
    lock.try_lock().unwrap();
    // The boundary: an owner that dies after the watch ends goes unrecorded,
    // and nothing later adds it.
    persistent::open()?.put(row)?;
    let (query, peer) = admitted(h)?;
    drop(peer);
    let turn = call(h, "turn.wait", query)?;
    lock.unlock()?;
    assert_eq!(machine_uncertain("test", inc), Some(true));
    // The daemon's next look still announces it, once and against no turn. A
    // seat held by a turn or call is left to that holder.
    let announced = || -> Vec<Value> {
        let s = h.state.lock().unwrap();
        let of = |e: &&Value| e["event"] == "seat.uncertain" && e["incarnation"] == inc;
        s.events.iter().filter(of).cloned().collect()
    };
    let before_look = announced().len();
    h.state.lock().unwrap().busy.insert("test".into());
    h.look()?;
    assert_eq!(announced().len(), before_look);
    h.state.lock().unwrap().busy.remove("test");
    // A look's rows can be stale by the time it publishes: the seat recovered or
    // started again in between, or the venue now held.
    let stale = || vec![("test".to_owned(), inc.to_owned())];
    let mut recovered = row.clone();
    recovered["phase"] = json!("stopped");
    let mut replaced = row.clone();
    replaced["incarnation"] = json!("i-another");
    for now in [&recovered, &replaced] {
        persistent::open()?.put(now)?;
        assert!(!h.state.lock().unwrap().announce_uncertain(stale()));
    }
    persistent::open()?.put(row)?;
    let venue_held = persistent::open()?;
    assert!(!h.state.lock().unwrap().announce_uncertain(stale()));
    drop(venue_held);
    assert_eq!(announced().len(), before_look);
    h.look()?;
    h.look()?;
    let seen = announced();
    assert_eq!(seen.len(), before_look + 1, "{seen:?}");
    assert_eq!(seen.last().unwrap()["turn_id"], Value::Null);
    // A look whose list predates an announcement does not forget it.
    h.look_at(BTreeSet::new(), vec![])?;
    h.look()?;
    assert_eq!(announced().len(), before_look + 1);
    let scope = json!({"schema":"pomar.incident/v2","venue":venue,"seat":"test",
        "incarnation":inc,"turn":turn["turn_id"]});
    let restarted = hub(h.home.clone());
    restarted.restore(&seats()?)?;
    for reader in [h, &restarted] {
        assert_eq!(reader.incident(&scope)?["cursor"], 1);
    }
    lock.try_lock().unwrap();
    h.state.lock().unwrap().blocked.clear();
    for (died, kinds) in [(false, vec!["start"]), (true, vec!["start", "unconfirmed"])] {
        persistent::open()?.put(row)?;
        let (query, peer) = admitted(h)?;
        if died {
            lock.unlock()?;
        }
        drop(peer);
        let turn = call(h, "turn.wait", query)?;
        assert_eq!(turn["reason"], "peer_eof", "{turn}");
        assert_eq!(turn["teardown"] == "uncertain", died, "{turn}");
        let scope = json!({"schema":"pomar.incident/v2","venue":venue,"seat":"test",
            "incarnation":inc,"turn":turn["turn_id"]});
        let restarted = hub(h.home.clone());
        restarted.restore(&seats()?)?;
        for reader in [h, &restarted] {
            let seen = reader.incident(&scope)?;
            let events = seen["events"].as_array().unwrap();
            assert!(events.iter().map(|e| &e["kind"]).eq(kinds.iter()), "{seen}");
        }
        h.state.lock().unwrap().blocked.clear();
        if !died {
            continue;
        }
        // The stop is confirmed later, without `seat recover`. A second hub
        // looks, so that the steps below keep this incarnation unreconciled.
        let looking = hub(h.home.clone());
        looking.restore(&[])?;
        let seen = looking.incident(&scope)?;
        let reconciled =
            || looking.state.lock().unwrap().incidents.snapshot()["reconciled"].clone();
        persistent::open()?.put(&recovered)?;
        looking.state.lock().unwrap().busy.insert("test".into());
        looking.look()?;
        assert_eq!(reconciled(), Value::Null);
        looking.state.lock().unwrap().busy.remove("test");
        looking.look()?;
        assert_eq!(reconciled()[0][2], inc, "{}", reconciled());
        assert_eq!(looking.incident(&scope)?, seen);
        persistent::open()?.put(row)?;
    }
    // Every watch so far read the seat, so none of them cost coverage.
    let coverage = |h: &Arc<Hub>| -> Result<Value> {
        Ok(call(h, "daemon.status", json!({}))?["incident_coverage"].clone())
    };
    let before = coverage(h)?;
    // A venue taken after a good read: held to the end of the watch, the rest
    // is unknown. Released in time, the watch looks again.
    lock.try_lock().unwrap();
    for (hold, expected) in [(None, None), (Some(100), Some(false))] {
        persistent::open()?.put(row)?;
        let watched = inc.to_owned();
        let watch = thread::spawn(move || machine_uncertain("test", &watched));
        thread::sleep(Duration::from_millis(50));
        let venue_held = persistent::open()?;
        match hold {
            Some(ms) => {
                thread::sleep(Duration::from_millis(ms));
                drop(venue_held);
                assert_eq!(watch.join().unwrap(), expected);
            }
            None => {
                assert_eq!(watch.join().unwrap(), expected);
                drop(venue_held);
            }
        }
    }
    // The marker when the turn's ending cannot be written: before the index is
    // replaced a restart finds the turn still running, after it the new index.
    // Either way coverage must not read complete.
    let index = h.home.join("index");
    let clean = fs::read(&index)?;
    lock.unlock()?;
    for replaced in [false, true] {
        persistent::open()?.put(row)?;
        lock.try_lock().unwrap();
        let one = hub(h.home.clone());
        let (query, peer) = admitted(&one)?;
        let venue_held = persistent::open()?;
        if replaced {
            one.test_unsynced_home.store(true, Ordering::Release);
        } else {
            fs::set_permissions(&h.home, fs::Permissions::from_mode(0o500))?;
        }
        lock.unlock()?;
        drop(peer);
        let waited = call(&one, "turn.wait", query);
        fs::set_permissions(&h.home, fs::Permissions::from_mode(0o700))?;
        waited?;
        drop(venue_held);
        assert!(one.stopping.load(Ordering::Acquire), "{replaced}");
        let restarted = hub(h.home.clone());
        restarted.restore(&seats()?)?;
        assert_eq!(coverage(&restarted)?, "incomplete", "{replaced}");
        fs::write(&index, &clean)?;
    }
    lock.try_lock().unwrap();
    // The same gap seen from a turn: its owner dies with the connection while
    // the venue is held. It ends without waiting and records only its start.
    lock.try_lock().unwrap();
    persistent::open()?.put(row)?;
    let (query, peer) = admitted(h)?;
    let venue_held = persistent::open()?;
    lock.unlock()?;
    drop(peer);
    let turn = call(h, "turn.wait", query)?;
    drop(venue_held);
    assert_eq!(turn["reason"], "peer_eof", "{turn}");
    assert!(turn["teardown"] != "uncertain", "{turn}");
    assert_eq!(machine_uncertain("test", inc), Some(true));
    let scope = json!({"schema":"pomar.incident/v2","venue":venue,"seat":"test",
        "incarnation":inc,"turn":turn["turn_id"]});
    let restarted = hub(h.home.clone());
    restarted.restore(&seats()?)?;
    for reader in [h, &restarted] {
        let seen = reader.incident(&scope)?;
        let events = seen["events"].as_array().unwrap();
        assert!(events.iter().map(|e| &e["kind"]).eq(["start"].iter()), "{seen}");
        // The record cannot say what was missed, so coverage does.
        assert_eq!(coverage(reader)?, "incomplete");
    }
    assert_eq!(before, "complete");
    h.state.lock().unwrap().blocked.clear();
    assert_eq!(machine_uncertain("test", "i-another"), Some(false));
    Ok(())
}
fn restart_in_flight(h: &Arc<Hub>) -> Result {
    let (query, mut peer) = admitted(h)?;
    write_line(peer.get_mut(), &json!({"method":SENTINEL}))?;
    let mut stream = request(h, "turn.subscribe", query.clone())?;
    assert_eq!(next(&mut stream)?["seq"], 1);
    assert_eq!(next(&mut stream)?["seq"], 2);
    let restarted = hub(h.home.clone());
    restarted.restore(&seats()?)?;
    assert_failed(&restarted, &query, "daemon_restart", 3)?;
    // The first daemon's worker still owns the writer.
    assert_eq!(refusal(&restarted)?, "ERR_SEAT_BUSY");
    drop(peer);
    call(h, "turn.wait", query)?;
    assert_eq!(refusal(&restarted)?, "restart interrupted incarnation");
    h.state.lock().unwrap().blocked.clear();
    Ok(())
}

#[test]
fn control_roundtrip() -> Result {
    // Isolate POMAR_VENUE from concurrent workspace tests.
    if env::var_os("POMAR_CONTROL_CHILD").is_none() {
        let mut parent = env::temp_dir().canonicalize()?;
        if venue::ci_sockets(&parent.join("p-0123456789abcdef/v")).is_err() {
            parent = Path::new("/tmp").canonicalize()?;
        }
        let root = parent.join(persistent::random("p")?);
        owner::mkdir(&root)?;
        let status = std::process::Command::new(env::current_exe()?)
            .args([
                "--exact",
                "control::tests::control_roundtrip",
                "--nocapture",
            ])
            .env("POMAR_CONTROL_CHILD", "1")
            .env("POMAR_ORCHARD","1")
            .env("POMAR_VENUE", root.join("v"))
            .output()?;
        fs::remove_dir_all(root)?;
        assert!(
            status.status.success(),
            "{}",
            String::from_utf8_lossy(&status.stderr)
        );
        return Ok(());
    }
    venue::command(&["venue", "init", "--rpc-only"])?;
    let v = persistent::open()?;
    let home = v.root.join(".control");
    owner::mkdir(&home)?;
    let dir = v.root.join("retained/test");
    owner::mkdir(dir.parent().unwrap())?;
    owner::mkdir(&dir)?;
    let inc = "i-0123456789abcdef";
    let d = dir.join(inc);
    owner::mkdir(&d)?;
    let m = dir.metadata()?;
    let row = json!({"state":"ready","kind":"seat","class":"retained","id":"test","incarnation":inc,"mode":"rpc","agent":"codex","phase":"starting","environment":"seat-test","session":"s-test","ino":m.ino(),"dev":m.dev(),"memory":1024,"cpus":1,"disk":0});
    let lock = File::open(&dir)?;
    lock.try_lock().unwrap();
    v.put(&row)?;
    drop(v);
    let mut st = row.clone();
    st["phase"] = json!("running");
    st["vm_stopped"] = json!("false");
    save(&d.join(format!("vm-status-{inc}.json")), &st)?;
    save(&d.join("rust-trial.json"), &row)?;
    let h = hub(home.clone());
    h.restore(&seats()?)?;
    let view=call(&h,"orchard.control",json!({"schema":"pomar.orchard/v1","op":"list"}))?;
    assert_eq!(view["data"]["seats"][0]["name"],"test","{view}");
    let mut action=json!({"schema":"pomar.orchard/v1","op":"park","venue":view["venue"],
        "generation":"old","name":"test","session":"s-test","phase":"running","agent":"codex","incarnation":inc});
    assert_eq!(call(&h,"orchard.control",action.clone())?["error"],"refresh required");
    action["generation"]=view["generation"].clone();
    action["session"]=json!("reused");
    assert_eq!(call(&h,"orchard.control",action.clone())?["error"],"stale seat");
    action["session"]=json!("s-test");
    assert!(h
        .wake("second", &Value::Null)
        .unwrap_err()
        .to_string()
        .contains("ERR_SEAT_LIMIT"));
    let (a, mut vendor) = UnixStream::pair()?;
    *h.test_rpc.lock().unwrap() = Some(a);
    let start = json!({"seat":"test","payload":{"id":1,"method":"ask"},"idempotency_key":"k"});
    let t = call(&h, "turn.start", start.clone())?;
    assert_eq!(t["status"], "running", "{t}");
    let id = t["turn_id"].clone();
    assert_eq!(call(&h, "turn.start", start.clone())?["turn_id"], id);
    assert_eq!(
        call(&h, "turn.start", json!({"seat":"test","payload":{}}))?["error"],
        "ERR_SEAT_BUSY"
    );
    assert!(persistent::rpc_writer(&d).is_err());
    assert_eq!(
        call(&h, "daemon.stop", json!({}))?["error"],
        "ERR_SEAT_BUSY"
    );
    let mut input = String::new();
    BufReader::new(&vendor).read_line(&mut input)?;
    assert!(input.contains("ask"));
    action["op"]=json!("frames");
    action["turn"]=id.clone();
    let page=call(&h,"orchard.control",action.clone())?;
    assert!(page["data"]["frames"][0]["body"].is_null() && page["data"]["offset"].as_u64().is_some_and(|n|n>0),"{page}");
    assert!(!page.to_string().contains("ask"));

    let age = |h: &Arc<Hub>| -> Result<u64> {
        let status = call(h, "turn.status", json!({"turn_id":id}))?;
        Ok(status["last_output_age_ms"].as_u64().unwrap())
    };
    thread::sleep(Duration::from_millis(500));
    assert!(age(&h)? >= 500, "a silent turn ages");
    let mut first = request(&h, "turn.subscribe", json!({"turn_id":id}))?;
    let mut second = request(&h, "turn.subscribe", json!({"turn_id":id,"from_seq":2}))?;
    assert_eq!(next(&mut first)?["seq"], 1);
    write_line(&mut vendor, &json!({"method":"delta"}))?;
    assert_eq!(next(&mut first)?["seq"], 2);
    assert_eq!(next(&mut second)?["seq"], 2);
    assert!(age(&h)? < 500, "output resets the age");
    write_line(&mut vendor, &json!({"id":1,"result":{}}))?;
    for reader in [&mut first, &mut second] {
        assert_eq!(next(reader)?["seq"], 3);
        assert_eq!(next(reader)?["event"], "turn.completed");
    }
    let mut consumed = request(&h, "turn.subscribe", json!({"turn_id":id,"from_seq":5}))?;
    let confirmation = next(&mut consumed)?;
    assert_eq!(confirmation["event"], "turn.consumed");
    assert_eq!(confirmation["turn_id"], id);
    assert_eq!(confirmation["seq"], 4);
    let journal = h.journal(&t)?;
    assert_eq!(journal.metadata()?.mode() & 0o777, 0o600);
    let h = hub(home);
    h.restore(&seats()?)?;
    assert_eq!(call(&h, "turn.start", start)?["turn_id"], id);
    assert_eq!(
        call(&h, "turn.wait", json!({"turn_id":id}))?["status"],
        "completed"
    );
    let mut events = request(&h, "events.subscribe", json!({"seat":"test","since":1}))?;
    let mut generation = Value::Null;
    for kind in ["harness.busy", "turn.completed", "harness.idle"] {
        let e = next(&mut events)?;
        assert_eq!(e["event"], kind);
        assert_eq!(e["schema"], "pomar.events/v1");
        assert!(e["at_ms"].is_u64(), "{e}");
        generation = e["generation"].clone();
    }
    // A snapshot names the cursor to resume from and what is true at it.
    let now = call(&h, "events.snapshot", json!({}))?;
    assert_eq!(now["generation"], generation, "{now}");
    assert_eq!(now["turns"], json!([]), "{now}");
    let seat = now["seats"].as_array().unwrap().iter().find(|s| s["seat"] == "test").unwrap();
    assert_eq!(seat["harness"], "idle", "{now}");
    let resume = json!({"since":now["seq"],"venue":now["venue"],"generation":now["generation"]});
    let mut resumed = request(&h, "events.subscribe", resume)?;
    resumed.get_ref().set_read_timeout(Some(Duration::from_millis(400)))?;
    assert!(next(&mut resumed).is_err(), "nothing follows the snapshot yet");
    // An event published while the seat rows are read restarts the snapshot,
    // so its cursor is never older than its rows; one that cannot settle says so.
    let seq = now["seq"].as_u64().unwrap();
    h.test_snapshot_events.store(1, Ordering::Release);
    assert_eq!(call(&h, "events.snapshot", json!({}))?["seq"], seq + 1);
    h.test_snapshot_events.store(100, Ordering::Release);
    assert_eq!(call(&h, "events.snapshot", json!({}))?["error"], "unavailable");
    h.test_snapshot_events.store(0, Ordering::Release);
    assert_eq!(seat["busy"], false, "{now}");
    // busy is read now, not at the cursor: a call whose last event is already
    // in it still shows, and its end sends nothing.
    let busy = |h: &Arc<Hub>| -> Result<(Value, Value)> {
        let now = call(h, "events.snapshot", json!({}))?;
        let seat = now["seats"].as_array().unwrap().iter().find(|s| s["seat"] == "test").unwrap().clone();
        Ok((now["seq"].clone(), seat["busy"].clone()))
    };
    h.state.lock().unwrap().enter("test")?;
    let during = busy(&h)?;
    h.state.lock().unwrap().leave("test");
    let after = busy(&h)?;
    assert_eq!((&during.1, &after.1), (&json!(true), &json!(false)));
    assert_eq!(during.0, after.0);
    // The generation outlives the restart above, and another one is refused.
    assert_eq!(generation.as_str(), Some(h.state.lock().unwrap().generation.as_str()));
    for other in [
        json!({"since":1,"generation":"g-other","venue":h.venue_id()}),
        json!({"since":1,"generation":generation}),
    ] {
        let mut refused = request(&h, "events.subscribe", other)?;
        assert_eq!(next(&mut refused)?["error"], "event history expired");
    }
    // Exercise the actual control route with a subscriber and a single
    // vendor stream. A callback reuses the original request ID.
    let (a, peer) = UnixStream::pair()?;
    peer.set_read_timeout(Some(HANG))?;
    let mut peer = BufReader::new(peer);
    *h.test_rpc.lock().unwrap() = Some(a);
    let task = call(
        &h,
        "turn.start",
        json!({"seat":"test","payload":{"id":"1","method":"ask"}}),
    )?;
    let query = json!({"turn_id":task["turn_id"]});
    let mut stream = request(&h, "turn.subscribe", query.clone())?;
    assert_eq!(next(&mut peer)?["method"], "ask");
    assert_eq!(next(&mut stream)?["direction"], "out");
    write_line(
        peer.get_mut(),
        &json!({"jsonrpc":"2.0","id":"1","method":"session/request_permission"}),
    )?;
    let callback = next(&mut stream)?;
    assert_eq!(callback["seq"], 2);
    let response = json!({"jsonrpc":"2.0","id":"1","result":{"decision":"decline"}});
    let reply = json!({"turn_id":task["turn_id"],"expect_seq":callback["seq"],"payload":response});
    let written = call(&h, "turn.reply", reply.clone())?;
    assert_eq!(written["seq"], 3, "{written} {}", call(&h, "turn.status", query.clone())?);
    assert_eq!(next(&mut peer)?, response);
    assert_eq!(next(&mut stream)?["data"], response);
    assert_eq!(
        call(&h, "turn.reply", reply.clone())?["error"],
        "stale turn sequence"
    );
    assert!(persistent::rpc_writer(&d).is_err());
    write_line(peer.get_mut(), &json!({"id":"1","result":"done"}))?;
    assert_eq!(next(&mut stream)?["seq"], 4);
    assert_eq!(next(&mut stream)?["event"], "turn.completed");
    assert_eq!(call(&h, "turn.reply", reply)?["error"], "turn not running");
    incident_outlives_a_restart(&h)?;
    incident_keeps_the_first_durable_fact(&h)?;
    incident_outlives_the_turn_history(&h)?;
    incidents_are_listed_in_pages(&h)?;
    a_restart_during_a_turn_leaves_coverage_unknown(&h)?;
    failed_exchanges(&h)?;
    restart_in_flight(&h)?;
    let (a, _peer) = UnixStream::pair()?;
    *h.test_rpc.lock().unwrap() = Some(a);
    let second = call(&h, "turn.start", json!({"seat":"test","payload":{}}))?;
    let query = json!({"turn_id":second["turn_id"]});
    let mut cancelling = request(&h, "turn.cancel", query.clone())?;
    let mut pending = query;
    let mut first = String::new();
    for i in 0..3 {
        if i > 0 {
            fs::remove_file(d.join("stop"))?;
            persistent::open()?.put(&row)?;
        }
        let (_sock, _peer) = UnixStream::pair()?;
        if i == 1 {
            *h.test_rpc.lock().unwrap() = Some(_sock);
            let task = call(&h, "turn.start", json!({"seat":"test","payload":{},"timeout_ms":150}))?;
            pending = json!({"turn_id":task["turn_id"]});
        }
        if i == 2 {
            save(&d.join("denied-hosts.json"), &json!(["github.com:443"]))?;
            h.look()?;
            h.look()?;
            let refused: Vec<Value> = h
                .state
                .lock()
                .unwrap()
                .events
                .iter()
                .filter(|e| e["event"] == "egress.refused")
                .cloned()
                .collect();
            assert_eq!(refused.len(), 1);
            assert_eq!(refused[0]["host"], "github.com:443");
            assert_eq!(refused[0]["seat"], "test");
            assert_eq!(refused[0]["incarnation"], inc);
            h.state
                .lock()
                .unwrap()
                .last
                .insert("test".into(), Instant::now() - Duration::from_secs(2));
            h.park_idle()?;
        }
        let until = Instant::now() + HANG;
        while !d.join("stop").exists() {
            ensure(Instant::now() < until, "no stop")?;
            thread::sleep(Duration::from_millis(10));
        }
        if i < 2 {
            assert_eq!(call(&h, "turn.status",pending.clone())?["status"],"running");
            assert_eq!(call(&h,"seat.stop",json!({"name":"test"}))?["error"],"ERR_SEAT_BUSY");
        }
        // The first stop is answered by a receipt naming its own request, the
        // second by one naming the first turn's.
        let asked = fs::read_to_string(d.join("stop"))?;
        if i == 0 {
            let named: Value = serde_json::from_str(&asked)?;
            assert_eq!(named["turn"], pending["turn_id"]);
            assert_eq!(named["incarnation"], inc);
            first = asked;
        }
        if i < 2 {
            let mut receipt = st.clone();
            receipt["phase"] = json!("stopped");
            receipt["vm_stopped"] = json!("true");
            receipt["stop_request"] = json!(first);
            fs::remove_file(d.join(format!("vm-status-{inc}.json")))?;
            save(&d.join(format!("vm-status-{inc}.json")), &receipt)?;
        }
        let mut stopped = row.clone();
        stopped["phase"] = json!("stopped");
        stopped["clean"] = json!(true);
        persistent::open()?.put(&stopped)?;
        let expected = if i < 2 {
            let result = call(&h,"turn.wait",pending.clone())?;
            assert_eq!(result["teardown"],"stopped");
            assert_eq!(result["status"], if i==0 {"cancelled"} else {"timed_out"});
            if i==0 {assert_eq!(next(&mut cancelling)?["status"],"cancelled");}
            let venue = crate::read(&h.home.parent().unwrap().join("venue.json"))?["venue_id"].clone();
            let seen = call(&h, "turn.incident", json!({"schema":"pomar.incident/v2","venue":venue,
                "seat":"test","incarnation":inc,"turn":pending["turn_id"]}))?;
            let kinds: Vec<_> = seen["events"].as_array().unwrap().iter().map(|e| &e["kind"]).collect();
            let ended = if i == 0 { "cancelled" } else { "timed_out" };
            let expected: &[&str] = if i == 0 { &["start", "clean", ended] } else { &["start", ended] };
            assert_eq!(kinds, expected, "{seen}");
            fs::remove_file(d.join(format!("vm-status-{inc}.json")))?;
            save(&d.join(format!("vm-status-{inc}.json")), &st)?;

            "seat.stopped"
        } else {
            "seat.parked"
        };
        loop {
            if next(&mut events)?["event"] == expected {
                break;
            }
        }
    }
    // A look that finds the seat stopping keeps it watched, and what it refused
    // since the last look is read once after it has stopped.
    let mut hosts = vec!["github.com:443"];
    for (phase, host) in [("stopping", "example.org:443"), ("stopped", "example.net:443")] {
        let mut now = row.clone();
        now["phase"] = json!(phase);
        persistent::open()?.put(&now)?;
        hosts.push(host);
        fs::remove_file(d.join("denied-hosts.json"))?;
        save(&d.join("denied-hosts.json"), &json!(hosts))?;
        h.look()?;
    }
    fs::remove_file(d.join("denied-hosts.json"))?;
    save(&d.join("denied-hosts.json"), &json!(["late.example.org:443"]))?;
    h.look()?;
    let published: Vec<Value> = h
        .state
        .lock()
        .unwrap()
        .events
        .iter()
        .filter(|e| e["event"] == "egress.refused")
        .map(|e| e["host"].clone())
        .collect();
    assert_eq!(published, hosts);
    // A stale incarnation must report uncertainty and leave its replacement alone.
    fs::remove_file(d.join("stop"))?;
    persistent::open()?.put(&row)?;
    {
        let mut s=h.state.lock().unwrap();
        s.enter("test")?;
        s.turns.push_back(json!({"turn_id":"late","status":"running","seat":"test","incarnation":"i-old"}));
    }
    h.finish("late","test","i-old","timed_out",(None,None,None),0,Instant::now(),true,None);
    assert_eq!(h.state.lock().unwrap().find("late")?["teardown"],"uncertain");
    assert!(!d.join("stop").exists());
    h.state.lock().unwrap().blocked.clear();
    machine_loss_is_unconfirmed(&h, &d, &row, &lock)?;
    h.stopping.store(true, Ordering::Release);
    Ok(())
}

#[test]
fn interrupted_index_refuses_reexecution() -> Result {
    let root = env::temp_dir()
        .canonicalize()?
        .join(persistent::random("restore")?);
    owner::mkdir(&root)?;
    let home = root.join(".control");
    owner::mkdir(&home)?;
    let h = hub(home.clone());
    let row = json!({"id":"demo","incarnation":"i-1","phase":"running"});
    let mut s = State::default();
    s.turns.push_back(json!({"turn_id":"t-1","seat":"demo","incarnation":"i-1","key_hash":"digest","status":"running","seq":0}));
    h.persist(&s)?;
    let h = hub(home);
    h.restore(std::slice::from_ref(&row))?;
    let status = h.decorate(row);
    assert_eq!(status["requires_restart"], true);
    let s = h.state.lock().unwrap();
    assert_eq!(
        s.prior("demo", &json!("digest")).unwrap()["status"],
        "failed"
    );
    let kinds = s.events.iter().map(|e| e["event"].as_str().unwrap());
    assert!(kinds.eq(["turn.failed", "harness.state_unknown", "daemon.restarted"]));
    let generation = s.generation.clone();
    drop(s);
    let again = hub(h.home.clone());
    again.restore(&[])?;
    assert_eq!(again.state.lock().unwrap().generation, generation);
    // A restart closes what was open, and says whether a reply may have left.
    let pending = hub(h.home.clone());
    let mut s = State::default();
    s.turns.push_back(json!({"turn_id":"t-2","seat":"demo","incarnation":"i-1","status":"running","seq":0,
        "prompts":[{"frame":2,"writing":true},{"frame":3,"writing":false}]}));
    pending.persist(&s)?;
    let after = hub(h.home.clone());
    after.restore(&[])?;
    let closed: Vec<_> = after.state.lock().unwrap().events.iter()
        .filter(|e| e["event"] == "harness.prompt_closed")
        .map(|e| (e["frame"].clone(), e["unknown"].clone()))
        .collect();
    assert_eq!(closed, [(json!(2), json!(true)), (json!(3), json!(false))]);
    after.persist(&State { generation: generation.clone(), ..State::default() })?;
    // An index written before the harness map keeps what its events observed.
    let older = hub(h.home.clone());
    let mut s = State { generation: generation.clone(), ..State::default() };
    s.event("harness.idle", "demo", &json!("i-1"), &Value::Null);
    older.persist(&s)?;
    let index = h.home.join("index");
    let mut doc = crate::read(&index)?;
    doc.as_object_mut().unwrap().remove("harness");
    fs::write(&index, serde_json::to_vec(&doc)?)?;
    let upgraded = hub(h.home.clone());
    upgraded.restore(&[])?;
    assert_eq!(upgraded.state.lock().unwrap().harness["demo"], json!({"incarnation":"i-1","state":"idle"}));
    upgraded.persist(&State { generation: generation.clone(), ..State::default() })?;
    // This venue has no identifier, so no cursor can name it.
    for venue in [Value::Null, json!(5), json!("v-other")] {
        let cursor = json!({"venue":venue,"generation":generation});
        let mut refused = request(&again, "events.subscribe", cursor)?;
        assert_eq!(next(&mut refused)?["error"], "event history expired", "{venue}");
    }
    // A reader that follows one seat still learns that the daemon restarted.
    let mut seat = request(&again, "events.subscribe", json!({"seat":"demo"}))?;
    let seen: Vec<_> = (0..4).map(|_| next(&mut seat)).collect::<Result<_>>()?;
    assert_eq!(seen[3]["event"], "daemon.restarted");
    again.stopping.store(true, Ordering::Release);
    fs::remove_dir_all(root)
}

#[test]
fn private_endpoint_and_event_bound() -> Result {
    assert!(endpoint(Path::new(&format!("/{}", "é".repeat(52)))).is_err());
    let mut state = State::default();
    for _ in 0..MAX_EVENTS + 5 {
        state.event("seat.up", "test", &Value::Null, &Value::Null);
    }
    assert_eq!(state.events.len(), MAX_EVENTS);
    assert_eq!(state.events.front().unwrap()["seq"], 6);
    Ok(())
}

#[test]
fn callback_same_id_two_watchers() -> Result {
    let (local, vendor) = UnixStream::pair()?;
    vendor.set_read_timeout(Some(HANG))?;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let (published, ready) = std::sync::mpsc::channel();
    struct Sink(Vec<u8>, std::sync::mpsc::Sender<()>);
    impl Write for Sink {
        fn write(&mut self, b: &[u8]) -> Result<usize> {
            self.0.extend_from_slice(b);
            self.1.send(()).unwrap();
            Ok(b.len())
        }
        fn flush(&mut self) -> Result {
            Ok(())
        }
    }
    let worker = thread::spawn(move || -> Result<_> {
        let mut sink = Sink(Vec::new(), published);
        let status = wire::exchange(
            local,
            &[json!({"method":"ask","id":"1"})],
            wire::End::Id(json!("1")),
            Instant::now() + Duration::from_secs(3),
            &AtomicBool::new(false),
            rx,
            &mut wire::Journal::new("t", &mut sink),
        )?;
        Ok((status, wire::frames(&sink.0)?))
    });
    let mut peer = BufReader::new(vendor);
    assert_eq!(next(&mut peer)?["method"], "ask");
    write_line(
        peer.get_mut(),
        &json!({"jsonrpc":"2.0","method":"session/request_permission","id":"1"}),
    )?;
    // Wait for the owner to journal the callback without relying on a sleep.
    let response = json!({"jsonrpc":"2.0","id":"1","result":{"decision":"decline"}});
    let send = || -> Result<_> {
        let (reply, ack) =
            wire::Reply::parse(&json!({"expect_seq":2,"payload":[response,{"type":"extra"}]}))?;
        tx.send(reply).map_err(|_| io::Error::other("closed"))?;
        Ok(ack)
    };
    for _ in 0..2 {
        ready.recv_timeout(Duration::from_secs(2)).unwrap();
    }
    let a = send()?;
    let b = send()?;
    let x = a.recv_timeout(Duration::from_secs(2)).unwrap();
    let y = b.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(x?, 4);
    assert_eq!(y.unwrap_err().to_string(), "stale turn sequence");
    assert_eq!(next(&mut peer)?, response);
    assert_eq!(next(&mut peer)?["type"], "extra");
    write_line(peer.get_mut(), &json!({"id":"1","result":"done"}))?;
    let (status, frames) = worker.join().unwrap()?;
    assert_eq!(status, "completed");
    assert_eq!(frames.len(), 5);
    for (i, dir) in ["out", "in", "out", "out", "in"].iter().enumerate() {
        assert_eq!(frames[i]["direction"], *dir);
        assert_eq!(frames[i]["seq"], i + 1);
    }
    Ok(())
}

#[test]
fn reply_limits_and_blocked_deadline() -> Result {
    for p in [
        json!({"payload":[]}),
        json!({"payload":[1]}),
        json!({"payload":vec![json!({});17]}),
        json!({"payload":{},"expect_seq":-1}),
        json!({"payload":{"x":"a".repeat(rpc_call::MAX_LINE)}}),
    ] {
        assert!(wire::Reply::parse(&p).is_err());
    }
    let (a, _peer) = UnixStream::pair()?;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let (batch, ack) =
        wire::Reply::parse(&json!({"payload":vec![json!({"x":"x".repeat(60000)});16]}))?;
    tx.send(batch).unwrap();
    let mut sink = io::sink();
    let mut log = wire::Journal::new("t", &mut sink);
    let result = wire::exchange(
        a,
        &[json!({})],
        wire::End::Id(json!(1)),
        Instant::now() + Duration::from_millis(120),
        &AtomicBool::new(false),
        rx,
        &mut log,
    )?;
    assert_eq!(result, "timed_out");
    assert!(ack.recv().is_err());
    Ok(())
}

#[test]
fn unsent_reply_loses_race_to_terminal_result() -> Result {
    unsent_reply_race(false)
}

#[test]
fn unsent_reply_reservation_does_not_block_terminal_frame() -> Result {
    unsent_reply_race(true)
}

fn unsent_reply_race(at_budget_edge: bool) -> Result {
    let (local, vendor) = UnixStream::pair()?;
    let filler = local.try_clone()?;
    filler.set_nonblocking(true)?;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let (published, ready) = std::sync::mpsc::channel();
    struct Sink(UnixStream, std::sync::mpsc::Sender<()>, bool);
    impl Write for Sink {
        fn write(&mut self, b: &[u8]) -> Result<usize> {
            if !self.2 {
                // After the initial frame, fill the send buffer so the reply
                // is admitted but cannot write a byte.
                self.2 = true;
                while (&self.0).write(&[0u8; 4096]).is_ok() {}
            }
            self.1.send(()).unwrap();
            Ok(b.len())
        }
        fn flush(&mut self) -> Result {
            Ok(())
        }
    }
    let worker = thread::spawn(move || -> Result<_> {
        let mut sink = Sink(filler, published, false);
        let mut log = wire::Journal::new("t", &mut sink);
        if at_budget_edge {
            // The note fits exactly beside the reservation; the terminal
            // frame fits alone but not beside it.
            let ask = json!({"method":"ask","id":"1"});
            let note = json!({"type":"note"});
            let reply = json!({"type":"extra","pad":"x".repeat(4000)});
            let (l1, l2) = (log.line_len(1, "out", &ask), log.line_len(2, "in", &note));
            log.preload(wire::LIMIT - l1 - l2 - log.cost_of(&reply));
        }
        wire::exchange(
            local,
            &[json!({"method":"ask","id":"1"})],
            wire::End::Id(json!("1")),
            Instant::now() + Duration::from_secs(5),
            &AtomicBool::new(false),
            rx,
            &mut log,
        )
    });
    ready.recv_timeout(Duration::from_secs(2)).unwrap();
    let (reply, ack) =
        wire::Reply::parse(&json!({"payload":{"type":"extra","pad":"x".repeat(4000)}}))?;
    tx.send(reply).unwrap();
    let mut vendor = vendor;
    // A journaled frame after the send proves a later iteration admitted it.
    write_line(&mut vendor, &json!({"type":"note"}))?;
    ready.recv_timeout(Duration::from_secs(2)).unwrap();
    write_line(&mut vendor, &json!({"id":"1","result":"done"}))?;
    assert_eq!(worker.join().unwrap()?, "completed");
    let failure = ack.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(failure.unwrap_err().to_string(), "turn already ended");
    Ok(())
}

#[test]
fn partly_written_reply_fails_turn_but_journals_terminal_frame() -> Result {
    partly_written_reply(false)
}

#[test]
fn partly_written_reply_reservation_does_not_drop_terminal_frame() -> Result {
    partly_written_reply(true)
}

fn partly_written_reply(at_budget_edge: bool) -> Result {
    let (local, vendor) = UnixStream::pair()?;
    // Some Linux defaults accept the entire 200 KB payload in one write.
    // Force backpressure on this fixture only, independent of host tuning.
    {
        use std::os::fd::AsRawFd;
        let size: libc::c_int = 8192;
        // SAFETY: local is live and size is a correctly sized integer.
        let rc = unsafe {
            libc::setsockopt(
                local.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_SNDBUF,
                std::ptr::from_ref(&size).cast(),
                std::mem::size_of_val(&size) as libc::socklen_t,
            )
        };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let (published, ready) = std::sync::mpsc::channel();
    struct Sink(Vec<u8>, std::sync::mpsc::Sender<()>);
    impl Write for Sink {
        fn write(&mut self, b: &[u8]) -> Result<usize> {
            self.0.extend_from_slice(b);
            self.1.send(()).unwrap();
            Ok(b.len())
        }
        fn flush(&mut self) -> Result {
            Ok(())
        }
    }
    let worker = thread::spawn(move || -> Result<_> {
        let mut sink = Sink(Vec::new(), published);
        let mut log = wire::Journal::new("t", &mut sink);
        if at_budget_edge {
            // The reply's reservation fills the journal: the terminal frame
            // fits only once the abandoned reply gives it back.
            let (l1, l2) = (
                log.line_len(1, "out", &json!({"method":"ask","id":"1"})),
                log.line_len(2, "in", &json!({"type":"note"})),
            );
            log.preload(wire::LIMIT - l1 - l2 - log.cost_of(&json!({"pad":"x".repeat(200000)})));
        }
        let result = wire::exchange(
            local,
            &[json!({"method":"ask","id":"1"})],
            wire::End::Id(json!("1")),
            Instant::now() + Duration::from_secs(5),
            &AtomicBool::new(false),
            rx,
            &mut log,
        );
        Ok((result, wire::frames(&sink.0)?))
    });
    ready.recv_timeout(Duration::from_secs(2)).unwrap();
    // The peer never reads, so the first frame of this reply stays partial.
    let (reply, ack) = wire::Reply::parse(&json!({"payload":{"pad":"x".repeat(200000)}}))?;
    tx.send(reply).unwrap();
    let mut vendor = vendor;
    write_line(&mut vendor, &json!({"type":"note"}))?;
    ready.recv_timeout(Duration::from_secs(2)).unwrap();
    write_line(&mut vendor, &json!({"id":"1","result":"done"}))?;
    let (result, frames) = worker.join().unwrap()?;
    assert_eq!(result.unwrap_err().to_string(), "early_terminal_frame");
    assert_eq!(frames.last().unwrap()["data"]["result"], "done");
    assert!(ack.recv_timeout(Duration::from_secs(2)).is_err());
    Ok(())
}

#[test]
fn accepted_connection_is_blocking_and_delivers_a_large_reply() -> Result {
    let mut parent = env::temp_dir().canonicalize()?;
    if venue::ci_sockets(&parent.join("p-0123456789abcdef/v")).is_err() {
        parent = Path::new("/tmp").canonicalize()?;
    }
    let root = parent.join(persistent::random("p")?);
    owner::mkdir(&root)?;
    let path = root.join("s");
    let listener = std::os::unix::net::UnixListener::bind(&path)?;
    listener.set_nonblocking(true)?;
    let client = UnixStream::connect(&path)?;
    let wire = loop {
        match listener.accept() {
            Ok((w, _)) => break w,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(5)),
            Err(e) => return Err(e),
        }
    };
    prepare_connection(&wire)?;
    // Larger than the 8192-byte send buffer; the reader starts late.
    let reply = vec![b'x'; 1 << 20];
    let sent = reply.clone();
    let writer = thread::spawn(move || -> Result {
        let mut wire = wire;
        wire.write_all(&sent)
    });
    thread::sleep(Duration::from_millis(100));
    let mut got = Vec::new();
    let mut client = client;
    client.set_read_timeout(Some(HANG))?;
    while got.len() < reply.len() {
        let mut chunk = [0u8; 65536];
        let n = client.read(&mut chunk)?;
        assert!(n > 0, "connection closed after {} bytes", got.len());
        got.extend_from_slice(&chunk[..n]);
    }
    writer.join().unwrap()?;
    assert_eq!(got, reply);
    fs::remove_dir_all(root)?;
    Ok(())
}

fn failure(replies: &[u8]) -> &'static str {
    wire::reason(&simulate(b"{\"id\":1}", json!({}), replies).unwrap_err())
}
#[test]
fn failures_have_closed_reasons() -> Result {
    assert_eq!(failure(b""), "peer_eof");
    assert_eq!(failure(b"{\"type\":\"PRIVATE-SENTINEL\""), "peer_eof");
    assert_eq!(failure(b"PRIVATE-SENTINEL\n"), "invalid_frame");
    assert_eq!(failure(b"[\"PRIVATE-SENTINEL\"]\n"), "invalid_frame");
    // The limit counts the newline.
    let frame = |len: usize| {
        let mut line = format!("{{\"a\":\"{}\"}}", "x".repeat(len - 9));
        line.push('\n');
        assert_eq!(line.len(), len);
        line.into_bytes()
    };
    let read = |bytes: Vec<u8>| -> Result<&'static str> {
        let (local, mut peer) = UnixStream::pair()?;
        let server = thread::spawn(move || {
            let _ = peer.write_all(&bytes);
            peer
        });
        let result = wire::exchange(
            local,
            &[json!({"id":1})],
            wire::End::Id(json!(1)),
            Instant::now() + Duration::from_secs(2),
            &AtomicBool::new(false),
            std::sync::mpsc::sync_channel(1).1,
            &mut wire::Journal::new("test", &mut io::sink()),
        );
        drop(server.join().unwrap());
        result
    };
    // A frame of exactly the limit is read; the terminal one after it ends the turn.
    let terminal = b"{\"id\":1,\"result\":{}}\n".to_vec();
    assert_eq!(
        read([frame(rpc_call::MAX_LINE), terminal].concat())?,
        "completed"
    );
    let error = read(frame(rpc_call::MAX_LINE + 1)).unwrap_err();
    assert_eq!(wire::reason(&error), "frame_too_large");

    struct Full;
    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> Result<usize> {
            Err(io::Error::other("PRIVATE-SENTINEL"))
        }
        fn flush(&mut self) -> Result {
            Ok(())
        }
    }
    for (preload, expected) in [(0, "journal_write"), (wire::LIMIT, "journal_limit")] {
        let (local, _peer) = UnixStream::pair()?;
        let mut sink = Full;
        let mut log = wire::Journal::new("test", &mut sink);
        log.preload(preload);
        let error = wire::exchange(
            local,
            &[json!({})],
            wire::End::Id(json!(1)),
            Instant::now() + Duration::from_secs(2),
            &AtomicBool::new(false),
            std::sync::mpsc::sync_channel(1).1,
            &mut log,
        )
        .unwrap_err();
        assert_eq!(wire::reason(&error), expected);
    }
    Ok(())
}
#[test]
fn provider_error_outlives_a_failed_journal_write() -> Result {
    // Takes the request, then refuses the provider's answer.
    struct Once(bool);
    impl Write for Once {
        fn write(&mut self, bytes: &[u8]) -> Result<usize> {
            if std::mem::replace(&mut self.0, true) {
                return Err(io::Error::other("PRIVATE-SENTINEL"));
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> Result {
            Ok(())
        }
    }
    let run = |reply: &[u8]| -> Result<(Result<&'static str>, Option<&'static str>)> {
        let (local, mut peer) = UnixStream::pair()?;
        peer.write_all(reply)?;
        let mut sink = Once(false);
        let mut log = wire::Journal::new("test", &mut sink);
        let outcome = wire::exchange(
            local,
            &[json!({"id":1})],
            wire::End::Id(json!(1)),
            Instant::now() + Duration::from_secs(2),
            &AtomicBool::new(false),
            std::sync::mpsc::sync_channel(1).1,
            &mut log,
        );
        Ok((outcome, log.lost))
    };
    let (outcome, lost) = run(b"{\"id\":1,\"error\":{}}\n")?;
    assert_eq!(
        settle(outcome, lost, true),
        ("failed", Some("provider_error"), Some("journal_write"), true)
    );
    // The diagnostic stands, but an unsaved frame establishes no incident fact.
    let prompt = [json!({"id":1,"method":"session/prompt"})];
    for fails in [true, false] {
        let (local, mut peer) = UnixStream::pair()?;
        peer.write_all(b"{\"id\":1,\"error\":{}}\n")?;
        let (mut broken, mut whole) = (Once(false), Vec::new());
        let sink: &mut dyn Write = if fails { &mut broken } else { &mut whole };
        let mut log = wire::Journal::new("test", sink);
        let done = wire::exchange(
            local,
            &prompt,
            wire::End::parse(&json!({}), &prompt)?,
            Instant::now() + Duration::from_secs(2),
            &AtomicBool::new(false),
            std::sync::mpsc::sync_channel(1).1,
            &mut log,
        )?;
        assert_eq!(done, "failed");
        assert_eq!(log.ending, Some(!fails));
    }
    // A success whose frame is lost is still a journal failure.
    let (outcome, lost) = run(b"{\"id\":1,\"result\":{}}\n")?;
    assert_eq!(
        settle(outcome, lost, true),
        ("failed", Some("journal_write"), None, true)
    );
    assert_eq!(
        settle(Ok("failed"), None, false),
        ("failed", Some("provider_error"), Some("journal_sync"), true)
    );
    assert_eq!(
        settle(Ok("completed"), None, false),
        ("failed", Some("journal_sync"), None, true)
    );
    assert!(!settle(Ok("failed"), None, true).3);
    Ok(())
}
#[test]
fn verdict_separates_the_provider_from_the_path_to_it() {
    assert_eq!(verdict(Ok("completed"), true), ("completed", None));
    assert_eq!(
        verdict(Ok("completed"), false),
        ("failed", Some("journal_sync"))
    );
    // The earlier, more specific cause stands.
    assert_eq!(
        verdict(Ok("failed"), false),
        ("failed", Some("provider_error"))
    );
    assert_eq!(
        verdict(Err(wire::fault("frame_too_large")), false),
        ("failed", Some("frame_too_large"))
    );
    assert_eq!(
        verdict(Err(io::Error::other("PRIVATE-SENTINEL")), true),
        ("failed", Some("transport"))
    );
    assert_eq!(verdict(Ok("timed_out"), false), ("timed_out", None));
    assert_eq!(verdict(Ok("cancelled"), false), ("cancelled", None));
}
#[test]
fn failure_reason_survives_status_wait_and_restart() -> Result {
    let root = env::temp_dir()
        .canonicalize()?
        .join(persistent::random("reason")?);
    owner::mkdir(&root)?;
    let home = root.join(".control");
    owner::mkdir(&home)?;
    let h = hub(home.clone());
    for (id, status, reason) in [
        ("t-1", "failed", Some("invalid_frame")),
        // A cancelled turn is not a failure, whatever the socket did.
        ("t-2", "cancelled", Some("peer_eof")),
        ("t-3", "completed", None),
    ] {
        {
            let mut s = h.state.lock().unwrap();
            s.enter("demo")?;
            s.turns.push_back(json!({"turn_id":id,"seat":"demo","incarnation":"i-1","key_hash":"digest","status":"running","seq":0}));
        }
        if status == "cancelled" {
            let flag = Arc::new(AtomicBool::new(true));
            h.state.lock().unwrap().cancels.insert(id.into(), flag);
        }
        let ambiguous = status != "completed";
        let cause = (reason, None);
        h.finish(id, "demo", "i-1", status, (cause.0, cause.1, None), 3, Instant::now(), ambiguous, None);
    }
    let check = |h: &Arc<Hub>| -> Result {
        for method in ["turn.status", "turn.wait"] {
            let failed = call(h, method, json!({"turn_id":"t-1"}))?;
            assert_eq!(failed["reason"], "invalid_frame", "{method} {failed}");
            for id in ["t-2", "t-3"] {
                let other = call(h, method, json!({"turn_id":id}))?;
                assert!(other.get("reason").is_none(), "{method} {other}");
            }
        }
        Ok(())
    };
    check(&h)?;
    let restarted = hub(home);
    restarted.restore(&[])?;
    check(&restarted)?;
    fs::remove_dir_all(root)
}

#[test]
fn only_a_finished_provider_turn_is_completed() -> Result {
    let codex = wire::End::Field("method".into(), "turn/completed".into());
    let turn = |turn: Value| {
        codex.terminal(&json!({"method":"turn/completed","params":{"turn":turn}}))
    };
    assert_eq!(turn(json!({"status":"completed"})), Some("completed"));
    assert_eq!(turn(json!({"status":"failed"})), Some("failed"));
    for status in ["interrupted", "inProgress", "unknown"] {
        assert_eq!(turn(json!({ "status": status })), Some("unfinished"));
    }
    assert_eq!(turn(json!({})), Some("unfinished"));
    let prompt = [json!({"id":1,"method":"session/prompt"})];
    let acp = wire::End::parse(&json!({}), &prompt)?;
    let reply = |result: Value| acp.terminal(&json!({"id":1,"result":result}));
    for stop in ["end_turn", "max_tokens", "max_turn_requests", "refusal"] {
        assert_eq!(reply(json!({ "stopReason": stop })), Some("completed"));
    }
    for result in [
        json!({"stopReason":"cancelled"}),
        json!({"stopReason":"unknown"}),
        json!({"stopReason":null}),
        json!({}),
    ] {
        assert_eq!(reply(result), Some("unfinished"));
    }
    // Another protocol's field neither stands in nor is overruled.
    let mixed = json!({"id":1,"result":{},"params":{"turn":{"status":"completed"}}});
    assert_eq!(acp.terminal(&mixed), Some("unfinished"));
    assert_eq!(
        codex.terminal(&json!({"method":"turn/completed","params":{"turn":{"status":"completed"}},"result":{"stopReason":"cancelled"}})),
        Some("unfinished")
    );
    // A request that is not a prompt has no stop reason to give.
    let other = wire::End::parse(&json!({}), &[json!({"id":1,"method":"thread/start"})])?;
    assert_eq!(
        other.terminal(&json!({"id":1,"result":{}})),
        Some("completed")
    );
    assert_eq!(
        verdict(Ok("unfinished"), true),
        ("failed", Some("unfinished_turn"))
    );
    Ok(())
}

#[test]
fn a_turn_carries_one_codex_start() -> Result {
    let start = |id: u64, method: &str| json!({"id":id,"method":method,"params":{"threadId":"t"}});
    for second in ["turn/start", "review/start"] {
        let frames = [start(1, "turn/start"), start(2, second)];
        assert!(wire::End::parse(&json!({}), &frames).is_err());
    }
    // Nor can a start share its id with another request, or go without one.
    let other = json!({"id":1,"method":"thread/read"});
    for frames in [
        vec![other.clone(), start(1, "turn/start")],
        vec![start(1, "turn/start"), other.clone()],
        vec![json!({"method":"turn/start"})],
    ] {
        assert!(wire::End::parse(&json!({}), &frames).is_err());
    }
    // A reply cannot add one either, and the running turn goes on.
    let frames = [start(1, "turn/start")];
    let end = wire::End::parse(&json!({"until_field":"method=turn/completed"}), &frames)?;
    let (second, refused) = wire::Reply::parse(&json!({"payload":[start(2, "turn/start")]}))?;
    let (reuse, reused) = wire::Reply::parse(&json!({"payload":[other]}))?;
    let (replies, inbox) = std::sync::mpsc::sync_channel(2);
    replies.send(second).unwrap();
    replies.send(reuse).unwrap();
    let (local, peer) = UnixStream::pair()?;
    let server = thread::spawn(move || -> Result {
        let mut peer = BufReader::new(peer);
        assert!(peer.read_line(&mut String::new())? > 0);
        let answers = format!(
            "{}\n{}",
            json!({"id":1,"result":{"turn":{"id":"u"}}}),
            completion("t", "u")
        );
        peer.get_mut().write_all(answers.as_bytes())
    });
    let mut journal = Vec::new();
    let done = wire::exchange(
        local,
        &frames,
        end,
        Instant::now() + Duration::from_secs(2),
        &AtomicBool::new(false),
        inbox,
        &mut wire::Journal::new("test", &mut journal),
    )?;
    server.join().unwrap()?;
    assert_eq!(done, "completed");
    assert!(refused.recv().unwrap().is_err());
    assert!(reused.recv().unwrap().is_err());
    assert_eq!(wire::frames(&journal)?.len(), 3);
    Ok(())
}
#[cfg(feature = "qualification-rendezvous")]
#[test]
fn rendezvous_roundtrip() -> Result {
    // Isolate POMAR_VENUE from concurrent workspace tests.
    if env::var_os("POMAR_RENDEZVOUS_CHILD").is_none() {
        let mut parent = env::temp_dir().canonicalize()?;
        if venue::ci_sockets(&parent.join("p-0123456789abcdef/v")).is_err() {
            parent = Path::new("/tmp").canonicalize()?;
        }
        let root = parent.join(persistent::random("p")?);
        owner::mkdir(&root)?;
        std::os::unix::fs::symlink(&root, root.join("alias"))?;
        let status = std::process::Command::new(env::current_exe()?)
            .args([
                "--exact",
                "control::tests::rendezvous_roundtrip",
                "--nocapture",
            ])
            .env("POMAR_RENDEZVOUS_CHILD", "1")
            .env("POMAR_QUALIFICATION_ROOT", root.join("alias").join("v"))
            .env("POMAR_VENUE", root.join("v"))
            .output()?;
        fs::remove_dir_all(root)?;
        assert!(
            status.status.success(),
            "{}",
            String::from_utf8_lossy(&status.stderr)
        );
        return Ok(());
    }
    venue::command(&["venue", "init", "--rpc-only"])?;
    let v = persistent::open()?;
    let home = v.root.join(".control");
    owner::mkdir(&home)?;
    let dir = v.root.join("retained/r0");
    owner::mkdir(dir.parent().unwrap())?;
    owner::mkdir(&dir)?;
    let inc = "i-0123456789abcdef";
    let d = dir.join(inc);
    owner::mkdir(&d)?;
    let m = dir.metadata()?;
    let row = json!({"state":"ready","kind":"seat","class":"retained","id":"r0","incarnation":inc,"mode":"rpc","agent":"codex","phase":"starting","environment":"seat-r0","session":"s-r0","ino":m.ino(),"dev":m.dev(),"memory":1024,"cpus":1,"disk":0});
    let lock = File::open(&dir)?;
    lock.try_lock().unwrap();
    v.put(&row)?;
    drop(v);
    let mut st = row.clone();
    st["phase"] = json!("running");
    st["vm_stopped"] = json!("false");
    save(&d.join(format!("vm-status-{inc}.json")), &st)?;
    save(&d.join("rust-trial.json"), &row)?;
    let h = hub(home.clone());
    h.restore(&seats()?)?;
    let (a, mut peer) = UnixStream::pair()?;
    *h.test_rpc.lock().unwrap() = Some(a);
    let run = call(
        &h,
        "turn.start",
        json!({"seat":"r0","payload":{"id":1,"method":"session/prompt"}}),
    )?;
    let t = field(&run, "turn_id")?;
    let until = Instant::now() + Duration::from_secs(10);
    let wait = |path: PathBuf| -> Result {
        while !path.exists() {
            ensure(Instant::now() < until, "missing marker")?;
            thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    };
    write_line(&mut peer, &json!({"id":1,"error":{"message":SENTINEL}}))?;
    let work = home.parent().unwrap().parent().unwrap();
    wait(work.join(format!("synced-{t}")))?;
    let q = json!({"turn_id":t});
    assert_eq!(call(&h, "turn.status", q.clone())?["status"], "running");
    let mut cancelled = request(&h, "turn.cancel", q.clone())?;
    wait(work.join(format!("observed-{t}")))?;
    wait(d.join("stop"))?;
    let asked = fs::read_to_string(d.join("stop"))?;
    assert_eq!(serde_json::from_str::<Value>(&asked)?["turn"], t);
    st["phase"] = json!("stopped");
    st["vm_stopped"] = json!("true");
    st["stop_request"] = json!(asked);
    fs::remove_file(d.join(format!("vm-status-{inc}.json")))?;
    save(&d.join(format!("vm-status-{inc}.json")), &st)?;
    let mut stopped = row.clone();
    stopped["phase"] = json!("stopped");
    stopped["clean"] = json!(true);
    persistent::open()?.put(&stopped)?;
    let outcome = next(&mut cancelled)?;
    assert_eq!(outcome["status"], "failed", "{outcome}");
    assert_eq!(outcome["reason"], "provider_error");
    assert_eq!(outcome["teardown"], "stopped");
    let scope = json!({"schema":"pomar.incident/v2","venue":h.venue_id(),"seat":"r0","incarnation":inc,"turn":t});
    let seen = h.incident(&scope)?;
    assert!(!seen.to_string().contains(SENTINEL));
    let kinds: Vec<_> = seen["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["kind"].as_str())
        .filter(|k| *k != "frame")
        .collect();
    assert_eq!(kinds, ["start", "failed", "clean"]);
    let restarted = hub(home);
    restarted.restore(&seats()?)?;
    assert_eq!(restarted.incident(&scope)?, seen);
    Ok(())
}

#[test]
fn legacy_limit_checks_authoritative_recovery_before_admission()->Result {
    let home=env::temp_dir().join(persistent::random("offline-test")?);
    owner::mkdir(&home)?;
    let h=hub(home.clone());
    {
        let mut s=h.state.lock().unwrap();
        for i in 0..4{
            let t=json!({"turn_id":format!("t-{i}"),"seat":"broken","incarnation":format!("i-{i}"),"teardown":"uncertain","incident":["start","unconfirmed"]});
            s.incidents.add(&t,0);
        }
    }
    let mut row=json!({"id":"broken","session":"s","phase":"stopped","incarnation":"i-1","recovery_pending":{}});
    assert_eq!(h.reserve_wake("broken",||Ok(vec![row.clone()])).unwrap_err().to_string(),"ERR_SEAT_UNRESOLVED_LIMIT");
    // Confirmed stopped without `seat recover`, which refuses a stopped row.
    row.as_object_mut().unwrap().remove("recovery_pending");
    let mut calls=0;
    h.reserve_wake("broken",||{
        let mut state=h.state.try_lock().expect("ledger scan must not hold state");
        calls+=1;
        if calls==1 {
            state.waking.insert("other".into());
            state.leave("other");
            return Ok(vec![]);
        }
        Ok(vec![row.clone()])
    })?;
    assert_eq!(calls,2);
    let reopened=hub(home.clone());
    reopened.restore(&[])?;
    reopened.state.lock().unwrap().incidents.admit("broken","s")?;
    fs::remove_dir_all(home)?;
    assert!(h.state.lock().unwrap().incidents.page(None,10,0).unwrap().0.len()==4);
    Ok(())
}

#[test]
fn streamed_index_matches_legacy_bytes_and_propagates_write_errors()->Result {
    let mut s=State::default();
    s.incidents.add(&json!({"turn_id":"t-1","seat":"s","incarnation":"i","teardown":"uncertain","incident":["start","unconfirmed"]}),1);
    s.event("turn.started","s",&json!("i"),&json!("t-2"));
    let expected=json!({"generation":s.generation,"harness":s.harness,"turns":s.turns,"events":s.events,"blocked":s.blocked,"incidents":s.incidents.snapshot()});
    let mut buf=vec![];s.write_index(&mut buf)?;
    assert_eq!(buf,serde_json::to_vec(&expected)?);
    assert!(s.write_index(&mut &mut [0u8;32][..]).is_err());
    Ok(())
}

#[test]
fn restore_repairs_recovery_committed_before_index_sync()->Result {
    let home=env::temp_dir().join(persistent::random("recover-test")?);
    owner::mkdir(&home)?;
    let h=hub(home.clone());
    let row=json!({"id":"s","incarnation":"i-1","session":"session-1","recovered":true,"phase":"stopped"});
    {
        let mut s=h.state.lock().unwrap();
        for i in 0..4 {
            let t=json!({"turn_id":format!("t-{i}"),"seat":"s","session":"session-1","incarnation":format!("i-{i}"),"teardown":"uncertain","incident":["start","unconfirmed"]});
            s.incidents.try_add(&t,1)?;
        }
        assert!(s.incidents.admit("s","session-1").is_err());
        h.persist(&s)?;
    }
    for rows in [vec![row],vec![]] {
        let reopened=hub(home.clone());
        reopened.restore(&rows)?;
        let s=reopened.state.lock().unwrap();
        s.incidents.admit("s","session-1")?;
        assert_eq!(s.incidents.page(None,8,u64::MAX).unwrap().0.len(),4);
    }
    fs::remove_dir_all(home)?;
    Ok(())
}

/// Runs `test` again in a child with its own venue, so the Orchard flag and
/// `POMAR_VENUE` never reach concurrent tests.
fn orchard_child(test: &str, flag: bool) -> Result<bool> {
    if env::var("POMAR_ORCHARD_CHILD").as_deref() == Ok(test) {
        return Ok(true);
    }
    let mut parent = env::temp_dir().canonicalize()?;
    if venue::ci_sockets(&parent.join("p-0123456789abcdef/v")).is_err() {
        parent = Path::new("/tmp").canonicalize()?;
    }
    let root = parent.join(persistent::random("p")?);
    owner::mkdir(&root)?;
    let mut child = std::process::Command::new(env::current_exe()?);
    child
        .args(["--exact", &format!("control::tests::{test}"), "--nocapture"])
        .env("POMAR_ORCHARD_CHILD", test)
        .env("POMAR_VENUE", root.join("v"))
        .env_remove("POMAR_ORCHARD");
    if flag {
        child.env("POMAR_ORCHARD", "1");
    }
    let done = child.output()?;
    fs::remove_dir_all(root)?;
    let out = String::from_utf8_lossy(&done.stdout);
    // A filter that matches no test would otherwise pass.
    assert!(
        done.status.success() && out.contains("1 passed"),
        "{out}{}",
        String::from_utf8_lossy(&done.stderr)
    );
    Ok(false)
}

/// A retained Codex seat that reads as running. The returned lock holds it so.
fn running_seat(name: &str, inc: &str) -> Result<File> {
    let v = persistent::open()?;
    let dir = v.root.join("retained").join(name);
    if !v.root.join("retained").try_exists()? {
        owner::mkdir(&v.root.join("retained"))?;
    }
    owner::mkdir(&dir)?;
    let d = dir.join(inc);
    owner::mkdir(&d)?;
    let m = dir.metadata()?;
    let row = json!({"state":"ready","kind":"seat","class":"retained","id":name,"incarnation":inc,"mode":"rpc","agent":"codex","phase":"starting","environment":format!("seat-{name}"),"session":format!("s-{name}"),"ino":m.ino(),"dev":m.dev(),"memory":1024,"cpus":1,"disk":0});
    let lock = File::open(&dir)?;
    lock.try_lock().unwrap();
    v.put(&row)?;
    drop(v);
    let mut status = row.clone();
    status["phase"] = json!("running");
    status["vm_stopped"] = json!("false");
    save(&d.join(format!("vm-status-{inc}.json")), &status)?;
    save(&d.join("rust-trial.json"), &row)?;
    Ok(lock)
}

fn control_home() -> Result<PathBuf> {
    let home = persistent::open()?.root.join(".control");
    owner::mkdir(&home)?;
    Ok(home)
}

fn orchard(h: &Arc<Hub>, p: &Value) -> Result<Value> {
    call(h, "orchard.control", p.clone())
}

const OPS: [&str; 12] = [
    "list", "create", "retire", "wake", "switch", "park", "recover", "diff", "start", "cancel",
    "reply", "frames",
];

#[test]
fn orchard_refuses_without_the_flag() -> Result {
    if !orchard_child("orchard_refuses_without_the_flag", false)? {
        return Ok(());
    }
    venue::command(&["venue", "init", "--rpc-only"])?;
    let _seat = running_seat("test", "i-0123456789abcdef")?;
    let h = hub(control_home()?);
    h.restore(&seats()?)?;
    for op in OPS {
        let reply = orchard(&h, &json!({"schema":"pomar.orchard/v1","op":op,"name":"test"}))?;
        assert_eq!(reply["error"], "orchard disabled", "{op}: {reply}");
    }
    assert!(h.state.lock().unwrap().busy.is_empty());
    Ok(())
}

#[test]
fn orchard_refuses_a_standard_venue() -> Result {
    if !orchard_child("orchard_refuses_a_standard_venue", true)? {
        return Ok(());
    }
    venue::command(&["venue", "init"])?;
    let h = hub(control_home()?);
    h.restore(&seats()?)?;
    for op in OPS {
        let reply = orchard(&h, &json!({"schema":"pomar.orchard/v1","op":op,"name":"test"}))?;
        assert_eq!(reply["error"], "wrong RPC venue", "{op}: {reply}");
    }
    Ok(())
}

#[test]
fn orchard_refuses_the_wrong_owner() -> Result {
    if !orchard_child("orchard_refuses_the_wrong_owner", true)? {
        return Ok(());
    }
    venue::command(&["venue", "init", "--rpc-only"])?;
    let _seat = running_seat("test", "i-0123456789abcdef")?;
    let _other = running_seat("other", "i-fedcba9876543210")?;
    let h = hub(control_home()?);
    h.restore(&seats()?)?;
    let list = json!({"schema":"pomar.orchard/v1","op":"list"});

    // A daemon whose home is not inside this venue owns none of its seats.
    let outside = persistent::open()?.root.parent().unwrap().join("elsewhere");
    owner::mkdir(&outside)?;
    let reply = orchard(&hub(outside), &list)?;
    assert_eq!(reply["error"], "unidentified venue", "{reply}");

    let view = orchard(&h, &list)?;
    let mine = json!({"schema":"pomar.orchard/v1","venue":view["venue"],"generation":view["generation"],
        "name":"test","session":"s-test","phase":"running","agent":"codex","incarnation":"i-0123456789abcdef"});
    let mut action = mine.clone();
    action["op"] = json!("park");
    action["venue"] = json!("another-venue");
    assert_eq!(orchard(&h, &action)?["error"], "refresh required");

    let (query, mut peer) = admitted(&h)?;
    // A turn is readable only while its seat runs the machine it ran on.
    let readable = |want: bool| -> Result {
        let listed = orchard(&h, &list)?;
        assert_eq!(listed["data"]["turns"][0]["readable"], want, "{listed}");
        Ok(())
    };
    readable(true)?;
    {
        let mut s = h.state.lock().unwrap();
        let real = s.turns[0]["incarnation"].clone();
        s.turns[0]["incarnation"] = json!("i-0000000000000000");
        drop(s);
        readable(false)?;
        h.state.lock().unwrap().turns[0]["incarnation"] = real;
    }
    let id = query["turn_id"].clone();
    // The other seat's scope is valid, and the turn is not its own.
    let mut theirs = mine.clone();
    theirs["name"] = json!("other");
    theirs["session"] = json!("s-other");
    theirs["incarnation"] = json!("i-fedcba9876543210");
    theirs["turn"] = id.clone();
    theirs["seq"] = json!(1);
    theirs["payload"] = json!({"id":1,"result":{}});
    for op in ["frames", "cancel", "reply"] {
        theirs["op"] = json!(op);
        let reply = orchard(&h, &theirs)?;
        assert_eq!(reply["error"], "stale turn", "{op}: {reply}");
    }
    assert_eq!(call(&h, "turn.status", json!({"turn_id":id}))?["status"], "running");

    // Removal names the seat and never takes a running one.
    let mut retire = mine.clone();
    retire["op"] = json!("retire");
    retire["name"] = json!("other");
    retire["session"] = json!("s-other");
    retire["incarnation"] = json!("i-fedcba9876543210");
    retire["confirm"] = json!("test");
    assert_eq!(orchard(&h, &retire)?["error"], "confirm seat removal");
    retire["confirm"] = json!("other");
    assert_eq!(orchard(&h, &retire)?["error"], "removal refused");
    assert!(persistent::open()?.root.join("retained/other").is_dir());
    assert!(!h.state.lock().unwrap().busy.contains("other"));

    write_line(peer.get_mut(), &json!({"id":1,"result":{}}))?;
    assert_eq!(call(&h, "turn.wait", query)?["status"], "completed");
    Ok(())
}

#[test]
fn orchard_refuses_a_stale_view() -> Result {
    if !orchard_child("orchard_refuses_a_stale_view", true)? {
        return Ok(());
    }
    venue::command(&["venue", "init", "--rpc-only"])?;
    let _seat = running_seat("test", "i-0123456789abcdef")?;
    let home = control_home()?;
    let h = hub(home.clone());
    h.restore(&seats()?)?;
    let view = orchard(&h, &json!({"schema":"pomar.orchard/v1","op":"list"}))?;
    let mut action = json!({"schema":"pomar.orchard/v1","op":"park","venue":view["venue"],
        "generation":view["generation"],"name":"test","session":"s-test","phase":"running",
        "agent":"codex","incarnation":"i-0123456789abcdef"});

    // The seat moved on after it was listed.
    for (key, old) in [
        ("incarnation", "i-fedcba9876543210"),
        ("session", "s-before"),
        ("phase", "stopped"),
        ("agent", "claude"),
    ] {
        let mut stale = action.clone();
        stale[key] = json!(old);
        assert_eq!(orchard(&h, &stale)?["error"], "stale seat", "{key}");

        // It can also move on between that check and the operation, so the
        // operation checks the scope again against the row it acts on.
        let p = json!({"name":"test","seat":"test","payload":{},"idempotency_key":key,"orchard_scope":stale});
        for op in ["seat.park", "seat.recover", "seat.wake", "seat.diff"] {
            let error = h.lifecycle(op, &p, false).unwrap_err().to_string();
            assert_eq!(error, "stale seat", "{op} {key}");
        }
        assert_eq!(h.start(&p).unwrap_err().to_string(), "stale seat", "{key}");
        let s = h.state.lock().unwrap();
        assert!(s.busy.is_empty() && s.starting.is_empty() && s.turns.is_empty(), "{key}");
    }

    // Callers cannot supply the internal scope themselves.
    let reply = call(&h, "turn.start", json!({"seat":"test","payload":{},"orchard_scope":action}))?;
    assert_eq!(reply["error"], "reserved parameter", "{reply}");

    // A replaced daemon answers nothing listed from the one before it.
    let restarted = hub(home);
    restarted.restore(&seats()?)?;
    assert_eq!(orchard(&restarted, &action)?["error"], "refresh required");
    action["op"] = json!("retire");
    action["confirm"] = json!("test");
    assert_eq!(orchard(&restarted, &action)?["error"], "refresh required");
    assert!(persistent::open()?.root.join("retained/test").is_dir());
    Ok(())
}

#[test]
fn orchard_retire_keeps_a_substituted_workspace() -> Result {
    use std::os::unix::fs::{symlink, MetadataExt, OpenOptionsExt};
    if !orchard_child("orchard_retire_keeps_a_substituted_workspace", true)? {
        return Ok(());
    }
    venue::command(&["venue", "init", "--rpc-only"])?;
    let v = persistent::open()?;
    let dir = v.root.join("retained/test");
    owner::mkdir(&v.root.join("retained"))?;
    owner::mkdir(&dir)?;
    let disk = dir.join("workspace.ext4");
    let image = |path: &Path| -> Result {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        io::Write::write_all(&mut f, b"workspace")?;
        Ok(())
    };
    image(&disk)?;
    let (m, st) = (dir.metadata()?, disk.metadata()?);
    v.put(&json!({"state":"ready","kind":"seat","class":"retained","id":"test","mode":"rpc",
        "agent":"codex","phase":"stopped","environment":"seat-test","session":"s-test",
        "ino":m.ino(),"dev":m.dev(),"disk_inode":st.ino(),"logical_disk":st.len(),
        "disk":4096,"memory":1024,"cpus":1}))?;
    drop(v);
    let h = hub(control_home()?);
    h.restore(&seats()?)?;
    let view = orchard(&h, &json!({"schema":"pomar.orchard/v1","op":"list"}))?;
    let retire = json!({"schema":"pomar.orchard/v1","op":"retire","venue":view["venue"],
        "generation":view["generation"],"name":"test","session":"s-test","phase":"stopped",
        "agent":"codex","incarnation":null,"confirm":"test"});
    let refused = |want: &str| -> Result {
        let reply = orchard(&h, &retire)?;
        assert_eq!(reply["error"], want, "{reply}");
        assert!(dir.is_dir());
        assert!(!h.state.lock().unwrap().busy.contains("test"));
        Ok(())
    };
    let original = dir.join("original");
    fs::rename(&disk, &original)?;

    // Same name, size and mode, but not the file the seat was given.
    image(&disk)?;
    refused("workspace missing or replaced")?;
    fs::remove_file(&disk)?;

    // A link to the right file is not that file.
    symlink(&original, &disk)?;
    refused("input path must be canonical")?;
    assert_eq!(fs::read(&original)?, b"workspace");
    fs::remove_file(&disk)?;

    fs::rename(&original, &disk)?;
    // A removal that stops while its row is being written leaves the row
    // unchanged and a partial file beside it.
    let pending = persistent::open()?.root.join("ledger/.pending");
    let partial = |path: &Path| -> Result {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        io::Write::write_all(&mut f, b"{\"state\":\"remov")?;
        Ok(())
    };
    partial(&pending)?;
    assert_eq!(persistent::open()?.report()?["unaccounted"], 0);
    assert!(!pending.try_exists()?);
    assert_eq!(persistent::open()?.item("seat", "test")?["state"], "ready");
    partial(&pending)?;
    let reply = orchard(&h, &retire)?;
    assert_eq!(reply["data"]["removed"], true, "{reply}");
    assert!(!dir.try_exists()?);
    Ok(())
}

#[test]
fn interrupted_removal_is_finished_and_spares_other_seats() -> Result {
    use std::os::unix::fs::MetadataExt;
    if !orchard_child("interrupted_removal_is_finished_and_spares_other_seats", true)? {
        return Ok(());
    }
    venue::command(&["venue", "init", "--rpc-only"])?;
    let v = persistent::open()?;
    let retained = v.root.join("retained");
    owner::mkdir(&retained)?;
    // Each row is what a removal leaves if it stops after recording itself.
    let stranded = |name: &str| -> Result<PathBuf> {
        let dir = retained.join(name);
        owner::mkdir(&dir)?;
        let m = dir.metadata()?;
        v.put(&json!({"state":"removing","kind":"seat","class":"retained","id":name,
            "mode":"rpc","agent":"codex","phase":"stopped","environment":format!("seat-{name}"),
            "session":format!("s-{name}"),"ino":m.ino(),"dev":m.dev(),
            "disk":0,"memory":1024,"cpus":1}))?;
        Ok(dir)
    };
    let gone = stranded("gone")?;
    fs::remove_dir(&gone)?;
    let half = stranded("half")?;
    fs::write(half.join("profile.json"), b"{}")?;
    // A directory put in a seat's place is not the one being removed.
    let swapped = stranded("swapped")?;
    fs::rename(&swapped, retained.join("aside"))?;
    owner::mkdir(&swapped)?;
    drop(v);

    assert!(seats()?.is_empty());
    assert!(!half.try_exists()?);
    assert!(swapped.is_dir());
    {
        let v = persistent::open()?;
        assert!(v.item("seat", "gone").is_err());
        assert!(v.item("seat", "half").is_err());
        assert_eq!(v.item("seat", "swapped")?["state"], "removing");
    }
    let h = hub(control_home()?);
    h.restore(&seats()?)?;
    let view = orchard(&h, &json!({"schema":"pomar.orchard/v1","op":"list"}))?;
    let retire = json!({"schema":"pomar.orchard/v1","op":"retire","venue":view["venue"],
        "generation":view["generation"],"name":"swapped","confirm":"swapped"});
    assert_eq!(orchard(&h, &retire)?["error"], "seat directory changed");

    // Once the recorded directory is back, asking again finishes the removal.
    fs::remove_dir(&swapped)?;
    fs::rename(retained.join("aside"), &swapped)?;
    let reply = orchard(&h, &retire)?;
    assert_eq!(reply["data"]["removed"], true, "{reply}");
    assert!(!swapped.try_exists()?);
    assert!(persistent::open()?.item("seat", "swapped").is_err());
    Ok(())
}

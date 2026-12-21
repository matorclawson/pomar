use super::*;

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
    let mut directions = vec![];
    let done = wire::exchange(
        local,
        &frames,
        end,
        Instant::now() + Duration::from_secs(2),
        &AtomicBool::new(false),
        |dir, _| {
            directions.push(dir.into());
            Ok(())
        },
    );
    server.join().unwrap()?;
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
#[test]
fn acknowledgement_before_completion() -> Result {
    let (status, frames) = simulate(
        b"{\"id\":1}\n{\"id\":2}\n",
        json!({"until_field":"method=turn/completed"}),
        b"{\"id\":2,\"result\":{}}\n{\"method\":\"text\"}\n{\"method\":\"turn/completed\"}\n",
    )?;
    assert_eq!(status, "completed");
    assert_eq!(frames.len(), 5);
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
            |_, _| Ok(()),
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
        deadline: 5000,
        state: Mutex::new(State::default()),
        stopping: AtomicBool::new(false),
        test_rpc: Mutex::new(None),
    })
}
fn request(h: &Arc<Hub>, method: &str, p: Value) -> Result<BufReader<UnixStream>> {
    let (mut a, b) = UnixStream::pair()?;
    a.set_read_timeout(Some(Duration::from_secs(4)))?;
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
    let mut first = request(&h, "turn.subscribe", json!({"turn_id":id}))?;
    let mut second = request(&h, "turn.subscribe", json!({"turn_id":id,"from_seq":2}))?;
    assert_eq!(next(&mut first)?["seq"], 1);
    write_line(&mut vendor, &json!({"method":"delta"}))?;
    assert_eq!(next(&mut first)?["seq"], 2);
    assert_eq!(next(&mut second)?["seq"], 2);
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
    assert_eq!(next(&mut events)?["event"], "turn.completed");
    let (a, _peer) = UnixStream::pair()?;
    *h.test_rpc.lock().unwrap() = Some(a);
    let second = call(&h, "turn.start", json!({"seat":"test","payload":{}}))?;
    let query = json!({"turn_id":second["turn_id"]});
    call(&h, "turn.cancel", query.clone())?;
    assert_eq!(call(&h, "turn.wait", query)?["status"], "cancelled");
    for i in 0..2 {
        if i == 1 {
            fs::remove_file(d.join("stop"))?;
            persistent::open()?.put(&row)?;
            h.state
                .lock()
                .unwrap()
                .last
                .insert("test".into(), Instant::now() - Duration::from_secs(2));
            h.park_idle()?;
        }
        let until = Instant::now() + Duration::from_secs(4);
        while !d.join("stop").exists() {
            ensure(Instant::now() < until, "no stop")?;
            thread::sleep(Duration::from_millis(10));
        }
        let mut stopped = row.clone();
        stopped["phase"] = json!("stopped");
        stopped["clean"] = json!(true);
        persistent::open()?.put(&stopped)?;
        let expected = if i == 0 {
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
    assert_eq!(s.events.back().unwrap()["event"], "turn.failed");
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

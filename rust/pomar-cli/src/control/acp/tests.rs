use super::*;
/// Only stops a hung test; see the control tests.
const HANG: Duration = Duration::from_secs(60);
fn hub(home: PathBuf) -> Arc<Hub> {
    Arc::new(Hub {
        home,
        ttl: 1,
        max: 1,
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
#[test]
fn daemon_roundtrip() -> Result {
    // Isolate POMAR_VENUE from concurrent workspace tests.
    if env::var_os("POMAR_ACP_CHILD").is_none() {
        let mut parent = env::temp_dir().canonicalize()?;
        if venue::ci_sockets(&parent.join("p-0123456789abcdef/v")).is_err() {
            parent = Path::new("/tmp").canonicalize()?;
        }
        let root = parent.join(persistent::random("p")?);
        owner::mkdir(&root)?;
        let status = std::process::Command::new(env::current_exe()?)
            .args([
                "--exact",
                "control::acp::tests::daemon_roundtrip",
                "--nocapture",
            ])
            .env("POMAR_ACP_CHILD", "1")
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
    let row = json!({"state":"ready","kind":"seat","class":"retained","id":"test","incarnation":inc,"mode":"rpc","agent":"agy","credential":"worker","phase":"starting","environment":"seat-test","session":"s-test","ino":m.ino(),"dev":m.dev(),"memory":1024,"cpus":1,"disk":0});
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
    // Only emulate boot and diff production. Real daemon owns the journal,
    // subscription, reply lease, stop fence and cancellation acknowledgement.
    for action in ["cancel", "eof", "park"] {
        if d.join("stop").exists() {
            fs::remove_file(d.join("stop"))?;
        }
        persistent::open()?.put(&row)?;
        let booted = Arc::new(AtomicBool::new(false));
        let dirty = Arc::new(AtomicBool::new(true));
        let hub = h.clone();
        let dial: Dial = Arc::new(move || {
            let (a, b) = UnixStream::pair()?;
            let (hub, booted, dirty) = (hub.clone(), booted.clone(), dirty.clone());
            thread::spawn(move || -> Result {
                let mut r = BufReader::new(b);
                let q = frame(&mut r, MAX * 2)?.unwrap();
                let out = r.get_mut();
                match q["method"].as_str().unwrap() {
                    "seat.status" if !booted.load(Ordering::Acquire) => {
                        write_line(out, &json!({"phase":"stopped"}))
                    }
                    "seat.wake" => {
                        assert_eq!(
                            q["params"],
                            json!({"name":"test","cred":"worker","mode":"rpc"})
                        );
                        booted.store(true, Ordering::Release);
                        write_line(out, &json!({"incarnation":inc}))
                    }
                    "seat.diff" => {
                        assert_eq!(q["params"]["incarnation"], inc);
                        write_line(
                            out,
                            &json!({"patch_hex":if dirty.swap(false,Ordering::AcqRel){"01"}else{""}}),
                        )
                    }
                    _ => hub.route(&q, out),
                }
            });
            Ok(a)
        });
        let opts = Options {
            seat: "test".into(),
            wake: true,
            cred: Some("worker".into()),
            park: true,
            timeout: Some(HANG.as_millis() as u64),
            ..Default::default()
        };
        let mut bridge = Bridge {
            opts,
            dial,
            inc: None,
            checked: false,
            unconfirmed: false,
            adapter: None,
        };
        let (tx, rx) = mpsc::sync_channel(8);
        let (out, read) = mpsc::channel();
        let send = tx.clone();
        let client = thread::spawn(move || {
            bridge.run(rx, send, &mut |v| out.send(v.clone()).map_err(|_| bad()))
        });
        let input = |v| tx.send(Event::Input(Ok(Some(v)))).unwrap();
        let receive = || read.recv_timeout(HANG).unwrap();
        input(json!({"jsonrpc":"2.0","id":0,"method":"initialize"}));
        assert_eq!(receive(), error(&json!(0), -32001, DIRTY));
        for (id, meth) in [
            "initialize",
            "session/new",
            "session/set_mode",
            "session/prompt",
            "session/prompt",
        ]
        .iter()
        .enumerate()
        {
            if id == 4 && action == "park" {
                tx.send(Event::Input(Ok(None))).unwrap();
                break;
            }
            let (a, b) = UnixStream::pair()?;
            b.set_read_timeout(Some(HANG))?;
            *h.test_rpc.lock().unwrap() = Some(a);
            let mut guest = BufReader::new(b);
            input(json!({"jsonrpc":"2.0","id":id,"method":meth,"params":{"sessionId":"s"}}));
            let q = frame(&mut guest, MAX)?.unwrap();
            assert_eq!(q["method"], *meth);
            if id == 1 {
                assert_eq!(q["params"]["cwd"], "/work");
            }
            if id >= 3 {
                let update =
                    json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s"}});
                write_line(guest.get_mut(), &update)?;
                assert_eq!(receive(), update);
                if id == 4 {
                    if action == "cancel" {
                        input(
                            json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"s"}}),
                        )
                    } else {
                        tx.send(Event::Input(Ok(None))).unwrap();
                    }
                    let until = Instant::now() + HANG;
                    while !d.join("stop").exists() {
                        ensure(Instant::now() < until, "cancel not sent")?;
                        thread::sleep(Duration::from_millis(10));
                    }
                    break;
                }
                let ask = json!({"jsonrpc":"2.0","method":"session/request_permission","id":id});
                write_line(guest.get_mut(), &ask)?;
                assert_eq!(receive(), ask);
                let answer = json!({"jsonrpc":"2.0","result":{"outcome":"cancelled"},"id":id});
                input(answer.clone());
                assert_eq!(frame(&mut guest, MAX)?.unwrap(), answer);
                write_line(guest.get_mut(), &update)?;
                assert_eq!(receive(), update);
            }
            let end = json!({"jsonrpc":"2.0","id":id,"result":{}});
            write_line(guest.get_mut(), &end)?;
            assert_eq!(receive(), end);
        }
        let until = Instant::now() + HANG;
        while !d.join("stop").exists() {
            ensure(Instant::now() < until, "missing stop")?;
            thread::sleep(Duration::from_millis(10));
        }
        assert!(read.try_recv().is_err());
        let mut stopped = row.clone();
        stopped["phase"] = json!("stopped");
        stopped["clean"] = json!(true);
        persistent::open()?.put(&stopped)?;
        if action == "cancel" {
            assert_eq!(receive()["result"]["stopReason"], "cancelled");
        }
        client.join().unwrap()?;
    }
    codex_turns(&h, &d, &row)
}
/// A Codex seat over the same real turn manager. The guest is the test.
fn codex_turns(h: &Arc<Hub>, d: &Path, row: &Value) -> Result {
    if d.join("stop").exists() {
        fs::remove_file(d.join("stop"))?;
    }
    let mut row = row.clone();
    row["agent"] = json!("codex");
    persistent::open()?.put(&row)?;
    // A seat reads as running only when its host's record names the same agent.
    fs::remove_file(d.join("rust-trial.json"))?;
    save(&d.join("rust-trial.json"), &row)?;
    h.state.lock().unwrap().blocked.clear();
    let hub = h.clone();
    let dial: Dial = Arc::new(move || {
        let (a, b) = UnixStream::pair()?;
        let hub = hub.clone();
        thread::spawn(move || -> Result {
            let mut r = BufReader::new(b);
            let q = frame(&mut r, MAX * 2)?.unwrap();
            hub.route(&q, r.get_mut())
        });
        Ok(a)
    });
    let open = || {
        let dial = dial.clone();
        let mut bridge = Bridge {
            opts: Options {
                seat: "test".into(),
                dirty: true,
                timeout: Some(HANG.as_millis() as u64),
                ..Default::default()
            },
            dial,
            inc: None,
            checked: false,
            unconfirmed: false,
            adapter: None,
        };
        let (tx, rx) = mpsc::sync_channel(8);
        let (out, read) = mpsc::channel();
        let send = tx.clone();
        let client = thread::spawn(move || {
            bridge.run(rx, send, &mut |v| out.send(v.clone()).map_err(|_| bad()))
        });
        (tx, read, client)
    };
    let guest = || -> Result<BufReader<UnixStream>> {
        let (a, b) = UnixStream::pair()?;
        b.set_read_timeout(Some(HANG))?;
        *h.test_rpc.lock().unwrap() = Some(a);
        Ok(BufReader::new(b))
    };
    // A thread the guest started but the daemon could not record is no session,
    // and the seat takes nothing more.
    let (tx, read, client) = open();
    let new = json!({"jsonrpc":"2.0","id":1,"method":"session/new","params":{"mcpServers":[]}});
    h.test_unsynced_journal.store(true, Ordering::Release);
    let mut g = guest()?;
    tx.send(Event::Input(Ok(Some(new.clone())))).unwrap();
    for _ in 0..2 {
        frame(&mut g, MAX)?.unwrap();
    }
    let start = frame(&mut g, MAX)?.unwrap();
    write_line(
        g.get_mut(),
        &json!({"id":start["id"],"result":{"thread":{"id":"unrecorded"}}}),
    )?;
    let end = read.recv_timeout(HANG).unwrap();
    assert_eq!(end["error"]["message"], UNRECORDED, "{end}");
    tx.send(Event::Input(Ok(Some(new)))).unwrap();
    let end = read.recv_timeout(HANG).unwrap();
    assert_eq!(end["error"]["message"], RESTART, "{end}");
    tx.send(Event::Input(Ok(None))).unwrap();
    client.join().unwrap()?;
    h.test_unsynced_journal.store(false, Ordering::Release);
    h.state.lock().unwrap().blocked.clear();

    let (tx, read, client) = open();
    let input = |v| tx.send(Event::Input(Ok(Some(v)))).unwrap();
    let receive = || read.recv_timeout(HANG).unwrap();
    input(json!({"jsonrpc":"2.0","id":0,"method":"initialize"}));
    let hi = receive();
    assert_eq!(hi["result"]["protocolVersion"], 1, "{hi}");

    let mut g = guest()?;
    input(json!({"jsonrpc":"2.0","id":1,"method":"session/new","params":{"mcpServers":[]}}));
    let hello = frame(&mut g, MAX)?.unwrap();
    assert_eq!(hello["method"], "initialize");
    assert_eq!(frame(&mut g, MAX)?.unwrap()["method"], "initialized");
    let start = frame(&mut g, MAX)?.unwrap();
    assert_eq!(start["method"], "thread/start");
    assert_eq!(
        start["params"],
        json!({"cwd":"/work","approvalPolicy":"untrusted"})
    );
    // As a guest initialized by an earlier bridge answers.
    write_line(
        g.get_mut(),
        &json!({"id":hello["id"],"error":{"code":-32600,"message":"Already initialized"}}),
    )?;
    write_line(
        g.get_mut(),
        &json!({"id":start["id"],"result":{"thread":{"id":"th"}}}),
    )?;
    assert_eq!(receive()["result"]["sessionId"], "th");

    for (id, status, synced) in [
        (2, "completed", true),
        (3, "failed", true),
        (4, "completed", false),
    ] {
        h.test_unsynced_journal.store(!synced, Ordering::Release);
        let mut g = guest()?;
        input(
            json!({"jsonrpc":"2.0","id":id,"method":"session/prompt","params":{"sessionId":"th","prompt":[{"type":"text","text":"hi"}]}}),
        );
        let start = frame(&mut g, MAX)?.unwrap();
        assert_eq!(start["method"], "turn/start");
        assert_eq!(
            start["params"],
            json!({"threadId":"th","input":[{"type":"text","text":"hi"}]})
        );
        let turn = format!("u{id}");
        write_line(
            g.get_mut(),
            &json!({"id":start["id"],"result":{"turn":{"id":turn}}}),
        )?;
        write_line(
            g.get_mut(),
            &json!({"method":"item/agentMessage/delta","params":{"threadId":"th","turnId":turn,"delta":"yes"}}),
        )?;
        let update = receive();
        assert_eq!(update["params"]["update"]["content"]["text"], "yes");
        // Another thread's completion ends nothing.
        write_line(
            g.get_mut(),
            &json!({"method":"turn/completed","params":{"threadId":"sub","turn":{"id":turn,"status":"completed"}}}),
        )?;
        write_line(
            g.get_mut(),
            &json!({"id":0,"method":"item/commandExecution/requestApproval","params":{"threadId":"th","turnId":turn,"itemId":"c1","command":"ls"}}),
        )?;
        let ask = receive();
        assert_eq!(ask["method"], "session/request_permission");
        input(
            json!({"jsonrpc":"2.0","id":ask["id"],"result":{"outcome":{"outcome":"selected","optionId":"allow"}}}),
        );
        assert_eq!(
            frame(&mut g, MAX)?.unwrap(),
            json!({"id":0,"result":{"decision":"accept"}})
        );
        write_line(
            g.get_mut(),
            &json!({"method":"turn/completed","params":{"threadId":"th","turn":{"id":turn,"status":status}}}),
        )?;
        let end = receive();
        assert_eq!(end["id"], id, "{end}");
        if !synced {
            // The guest said it completed; the daemon could not record that.
            assert_eq!(end["error"]["message"], UNRECORDED, "{end}");
        } else if status == "completed" {
            assert_eq!(end["result"]["stopReason"], "end_turn", "{end}");
        } else {
            assert_eq!(end["error"]["message"], "guest turn failed", "{end}");
        }
    }
    // Only the daemon's index write fails: the guest completed and the journal
    // synced, but a restart could not be promised the turn. Last, as it stops
    // the daemon.
    h.state.lock().unwrap().blocked.clear();
    h.test_unsynced_journal.store(false, Ordering::Release);
    let mut g = guest()?;
    input(
        json!({"jsonrpc":"2.0","id":5,"method":"session/prompt","params":{"sessionId":"th","prompt":[{"type":"text","text":"hi"}]}}),
    );
    let start = frame(&mut g, MAX)?.unwrap();
    write_line(
        g.get_mut(),
        &json!({"id":start["id"],"result":{"turn":{"id":"u5"}}}),
    )?;
    h.test_unsynced_home.store(true, Ordering::Release);
    write_line(
        g.get_mut(),
        &json!({"method":"turn/completed","params":{"threadId":"th","turn":{"id":"u5","status":"completed"}}}),
    )?;
    let end = receive();
    assert_eq!(end["id"], 5, "{end}");
    assert!(end["error"].is_object() && end.get("result").is_none(), "{end}");
    assert!(h.stopping.load(Ordering::Acquire));
    // The bridge cannot confirm a cancel on a stopping daemon, and says so.
    assert!(client.join().unwrap().is_err());
    Ok(())
}
#[test]
fn codex_approvals_default_to_no() -> Result {
    let mut c = codex::Codex::default();
    let new = json!({"id":1,"method":"session/new"});
    let claude::Request::Turn(turn) = c.request(&new)? else {
        panic!("no handshake");
    };
    c.inbound(
        &json!({"id":turn["expect_id"],"result":{"thread":{"id":"th"}}}),
        &json!(1),
    )?;
    let ask = |id: u64, thread: &str| json!({"id":id,"method":"item/fileChange/requestApproval","params":{"threadId":thread,"turnId":"u","itemId":"f"}});
    let claude::Request::Turn(turn) = c.request(
        &json!({"id":2,"method":"session/prompt","params":{"sessionId":"th","prompt":[{"type":"text","text":"hi"}]}}),
    )?
    else {
        panic!("no turn");
    };
    c.inbound(
        &json!({"id":turn["expect_id"],"result":{"turn":{"id":"u"}}}),
        &json!(2),
    )?;
    // Another thread's request, and one of a kind this bridge cannot show.
    for frame in [
        ask(1, "sub"),
        json!({"id":2,"method":"item/tool/call","params":{"threadId":"th"}}),
    ] {
        let out = c.inbound(&frame, &json!(2))?;
        assert!(matches!(&out[..], [claude::Out::Refuse(v)] if v["id"] == frame["id"]));
    }
    // The request names no file, so the question takes it from the item.
    let item = json!({"type":"fileChange","id":"f","status":"inProgress","changes":[{"path":"/work/a.rs"}]});
    c.inbound(
        &json!({"method":"item/started","params":{"threadId":"th","turnId":"u","item":item}}),
        &json!(2),
    )?;
    let out = c.inbound(&ask(3, "th"), &json!(2))?;
    let [claude::Out::Ask(key, question)] = &out[..] else {
        panic!("no question");
    };
    let shown = &question["params"]["toolCall"];
    assert_eq!(shown["title"], "/work/a.rs");
    assert_eq!(shown["rawInput"], item);
    let reply = json!({"id":key,"result":{"outcome":{"outcome":"cancelled"}}});
    assert_eq!(
        c.answer(&reply)?,
        Some(json!({"id":3,"result":{"decision":"decline"}}))
    );
    assert_eq!(c.answer(&reply)?, None);
    Ok(())
}

#[test]
fn limits_and_policy() -> Result {
    let (o, p) = parse(&[
        "--seat",
        "demo",
        "--venue",
        "/v",
        "--work-policy",
        "allow-dirty",
    ])?;
    assert!(o.dirty && !o.wake && !o.park);
    assert_eq!(p, Path::new("/v/pomar.sock"));
    for opt in [
        ["--seat", "a"],
        ["--work-policy", "skip"],
        ["--turn-timeout-ms", "0"],
    ] {
        assert!(parse(&["--seat", "demo", "--venue", "/v", opt[0], opt[1]]).is_err());
    }
    for mut bytes in [&b"{}"[..], b"[]\n", b"{   }\n"] {
        assert!(frame(&mut bytes, 4).is_err());
    }
    let mut q = json!({"method":"initialize","params":{"clientCapabilities":{"terminal":true,"fs":{},"other":true}}});
    constrain(&mut q)?;
    assert_eq!(q["params"]["clientCapabilities"], json!({"other":true}));
    assert!(constrain(&mut json!({"method":"session/new","params":{"mcpServers":[{}]}})).is_err());
    assert!(!cancelled(
        &json!({"method":"$/cancelRequest","params":{"id":"1"}}),
        &json!({"id":1})
    ));
    Ok(())
}

#[test]
fn refusal_before_guest_access() -> Result {
    for (status, message) in [
        (json!({"phase":"stopped"}), STOPPED),
        (json!({"phase":"running","requires_restart":true}), RESTART),
        (
            json!({"id":"test","phase":"running","mode":"pty","incarnation":"i"}),
            "running pinned RPC seat required",
        ),
    ] {
        let dial: Dial = Arc::new(move || {
            let (a, b) = UnixStream::pair()?;
            let status = status.clone();
            thread::spawn(move || -> Result {
                let mut r = BufReader::new(b);
                let q = frame(&mut r, MAX)?.unwrap();
                match q["method"].as_str().unwrap() {
                    "venue.status" => write_line(r.get_mut(), &json!({"rpc_only":true})),
                    "seat.status" => write_line(r.get_mut(), &status),
                    _ => panic!("unexpected guest access"),
                }
            });
            Ok(a)
        });
        let mut bridge = Bridge {
            opts: Options {
                seat: "test".into(),
                ..Default::default()
            },
            dial,
            inc: None,
            checked: false,
            unconfirmed: false,
            adapter: None,
        };
        let (tx, rx) = mpsc::sync_channel(2);
        pump(
            &b"{\"jsonrpc\":\"2.0\",\"id\":\"q\",\"method\":\"initialize\"}\n"[..],
            tx.clone(),
        );
        let mut replies = Vec::new();
        bridge.run(rx, tx, &mut |v| {
            replies.push(v.clone());
            Ok(())
        })?;
        assert_eq!(replies, [error(&json!("q"), -32001, message)]);
    }
    Ok(())
}

// Fake daemon: every method is answered except turn.start, whose behaviour
// is chosen per attempt (None drops the connection after reading the request).
fn start_bridge(replies: Vec<Option<Value>>) -> (Bridge, Arc<Mutex<Vec<Value>>>) {
    let inc = "i-0123456789abcdef";
    let seen = Arc::new(Mutex::new(Vec::new()));
    let script = Arc::new(Mutex::new(replies.into_iter()));
    let log = seen.clone();
    let dial: Dial = Arc::new(move || {
        let (a, b) = UnixStream::pair()?;
        let (script, log) = (script.clone(), log.clone());
        thread::spawn(move || -> Result {
            let mut r = BufReader::new(b);
            let q = frame(&mut r, MAX * 2)?.unwrap();
            let out = r.get_mut();
            match q["method"].as_str().unwrap() {
                "venue.status" => write_line(out, &json!({"rpc_only":true})),
                "seat.status" => write_line(
                    out,
                    &json!({"id":"test","phase":"running","mode":"rpc","incarnation":inc,"requires_restart":false}),
                ),
                "turn.start" => {
                    log.lock().unwrap().push(q["params"].clone());
                    match script.lock().unwrap().next().flatten() {
                        Some(reply) => write_line(out, &reply),
                        None => Ok(()),
                    }
                }
                other => panic!("unexpected {other}"),
            }
        });
        Ok(a)
    });
    let bridge = Bridge {
        opts: Options {
            seat: "test".into(),
            dirty: true,
            ..Default::default()
        },
        dial,
        inc: None,
        checked: false,
        unconfirmed: false,
        adapter: None,
    };
    (bridge, seen)
}
fn prompt() -> Value {
    json!({"jsonrpc":"2.0","id":1,"method":"session/prompt","params":{}})
}
const STARTED: fn() -> Value =
    || json!({"turn_id":"t-1","seat":"test","incarnation":"i-0123456789abcdef"});

#[test]
fn lost_turn_start_acknowledgement_is_reconciled() -> Result {
    let (mut bridge, seen) = start_bridge(vec![None, Some(STARTED())]);
    assert!(matches!(bridge.start(&prompt())?, Started::Turn(t) if t == "t-1"));
    let calls = seen.lock().unwrap();
    assert_eq!(calls.len(), 2);
    let key = calls[0]["idempotency_key"].as_str().unwrap();
    assert!(!key.is_empty());
    assert_eq!(calls[1]["idempotency_key"], key);
    Ok(())
}

#[test]
fn unconfirmed_turn_start_is_reported_not_forgotten() -> Result {
    let (mut bridge, seen) = start_bridge(vec![None, None, None]);
    assert_eq!(
        bridge.start(&prompt()).unwrap_err().to_string(),
        UNCONFIRMED
    );
    assert_eq!(seen.lock().unwrap().len(), 3);
    // A fresh request must not start another turn while the outcome of the
    // unconfirmed one is unknown, even if the daemon would now answer.
    assert_eq!(
        bridge.start(&prompt()).unwrap_err().to_string(),
        UNCONFIRMED
    );
    assert_eq!(seen.lock().unwrap().len(), 3);
    Ok(())
}

#[test]
fn rejected_turn_start_is_not_retried() -> Result {
    let (mut bridge, seen) = start_bridge(vec![Some(json!({"error":"seat busy"}))]);
    assert!(bridge.start(&prompt()).is_err());
    assert_eq!(seen.lock().unwrap().len(), 1);
    Ok(())
}

fn recorded(run: &str) -> Vec<Value> {
    include_str!("testdata/claude-2.1.357.jsonl")
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|l| l["run"] == run)
        .map(|l| l["frame"].clone())
        .collect()
}
fn claude_session() -> Result<claude::Claude> {
    let mut c = claude::Claude::default();
    c.request(&json!({"id":1,"method":"session/new"}))?;
    Ok(c)
}
fn names(out: &[claude::Out]) -> Vec<String> {
    out.iter()
        .map(|o| match o {
            claude::Out::Update(v) => v["params"]["update"]["sessionUpdate"]
                .as_str()
                .unwrap()
                .into(),
            claude::Out::Ask(..) => "ask".into(),
            claude::Out::Withdraw(_) => "withdraw".into(),
            claude::Out::Refuse(_) => "refuse".into(),
            claude::Out::Done(v) if v["result"].is_object() => {
                v["result"]["stopReason"].as_str().unwrap().into()
            }
            claude::Out::Done(_) => "error".into(),
        })
        .collect()
}

#[test]
fn claude_recorded_turns() -> Result {
    let allow = [
        "tool_call",
        "ask",
        "tool_call_update",
        "agent_message_chunk",
        "end_turn",
    ];
    let interrupt = ["tool_call", "ask", "withdraw", "tool_call_update", "error"];
    for (run, expected) in [("allow", allow), ("interrupt", interrupt)] {
        let mut c = claude_session()?;
        let mut seen = vec![];
        for frame in recorded(run) {
            seen.extend(c.inbound(&frame, &json!(2))?);
        }
        assert_eq!(names(&seen), expected, "{run}");
    }
    Ok(())
}

// The ACP id the bridge gave the permission request in this frame.
fn asked(c: &mut claude::Claude, frame: &Value) -> Result<String> {
    match c.inbound(frame, &json!(2))?.pop() {
        Some(claude::Out::Ask(key, _)) => Ok(key),
        _ => Err(bad()),
    }
}

#[test]
fn claude_permission_answers() -> Result {
    let ask = &recorded("allow")[1];
    let id = ask["request_id"].clone();
    for (option, behavior) in [("allow", "allow"), ("reject", "deny"), ("other", "deny")] {
        let mut c = claude_session()?;
        let key = asked(&mut c, ask)?;
        let v = json!({"id":key,"result":{"outcome":{"outcome":"selected","optionId":option}}});
        let sent = c.answer(&v)?.ok_or_else(bad)?;
        assert_eq!(sent["response"]["request_id"], id);
        assert_eq!(sent["response"]["response"]["behavior"], behavior);
        // An answer is good once.
        assert!(c.answer(&v)?.is_none());
    }
    let mut c = claude_session()?;
    let key = asked(&mut c, ask)?;
    c.inbound(
        &json!({"type":"control_cancel_request","request_id":id}),
        &json!(2),
    )?;
    assert!(c.answer(&json!({"id":key,"result":{}}))?.is_none());
    // Ids never issued are not late answers.
    assert!(c.answer(&json!({"id":id,"result":{}})).is_err());
    assert!(c
        .answer(&json!({"id":"pomar-permission-9","result":{}}))
        .is_err());
    Ok(())
}

#[test]
fn claude_bridge_roundtrip() -> Result {
    let ask = recorded("allow")[1].clone();
    let id = ask["request_id"].clone();
    let seen = Arc::new(Mutex::new(vec![]));
    let (answered, wait) = mpsc::sync_channel::<()>(1);
    let wait = Arc::new(Mutex::new(wait));
    let log = seen.clone();
    let dial: Dial = Arc::new(move || {
        let (a, b) = UnixStream::pair()?;
        let (ask, log, answered, wait) = (ask.clone(), log.clone(), answered.clone(), wait.clone());
        thread::spawn(move || -> Result {
            let mut reader = BufReader::new(b);
            let q = frame(&mut reader, MAX * 2)?.unwrap();
            log.lock().unwrap().push(q.clone());
            let out = reader.get_mut();
            match q["method"].as_str().unwrap() {
                "venue.status" => write_line(out, &json!({"rpc_only":true})),
                "seat.status" => write_line(
                    out,
                    &json!({"id":"test","phase":"running","mode":"rpc","agent":"claude","incarnation":"i-1"}),
                ),
                "turn.start" => write_line(
                    out,
                    &json!({"turn_id":"t-1","seat":"test","incarnation":"i-1"}),
                ),
                "turn.reply" => {
                    write_line(out, &json!({"turn_id":"t-1","seq":3}))?;
                    answered.send(()).map_err(|_| bad())
                }
                "turn.subscribe" => {
                    let delta = |seq: u64, data: &Value| json!({"turn_id":"t-1","event":"turn.delta","seq":seq,"direction":"in","data":data});
                    write_line(out, &delta(1, &ask))?;
                    wait.lock().unwrap().recv().map_err(|_| bad())?;
                    let result = json!({"type":"result","subtype":"success","is_error":false,"stop_reason":"end_turn"});
                    write_line(out, &delta(2, &result))?;
                    write_line(
                        out,
                        &json!({"turn_id":"t-1","event":"turn.completed","seq":3,"incarnation":"i-1","seat":"test"}),
                    )
                }
                _ => Err(bad()),
            }
        });
        Ok(a)
    });
    let mut bridge = Bridge {
        opts: Options {
            seat: "test".into(),
            dirty: true,
            ..Default::default()
        },
        dial,
        inc: None,
        checked: false,
        unconfirmed: false,
        adapter: None,
    };
    let (tx, rx) = mpsc::sync_channel(8);
    let client = tx.clone();
    let send = move |v: Value| client.send(Event::Input(Ok(Some(v)))).map_err(|_| bad());
    send(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}))?;
    // A prompt before any session reaches no turn.
    send(
        json!({"jsonrpc":"2.0","id":9,"method":"session/prompt","params":{"prompt":[{"type":"text","text":"early"}]}}),
    )?;
    send(json!({"jsonrpc":"2.0","id":1,"method":"session/new","params":{"mcpServers":[]}}))?;
    let close = tx.clone();
    let mut last = Value::Null;
    bridge.run(rx, tx, &mut |v| {
        if v["id"] == 1 {
            send(json!({"jsonrpc":"2.0","id":2,"method":"session/prompt","params":{"sessionId":v["result"]["sessionId"],"prompt":[{"type":"text","text":"hi"}]}}))?;
        } else if v["method"] == "session/request_permission" {
            send(json!({"jsonrpc":"2.0","id":v["id"],"result":{"outcome":{"outcome":"selected","optionId":"allow"}}}))?;
        } else if v["id"] == 2 {
            last = v.clone();
            close.send(Event::Input(Ok(None))).map_err(|_| bad())?;
        }
        Ok(())
    })?;
    assert_eq!(last["result"]["stopReason"], "end_turn");
    let seen = seen.lock().unwrap();
    assert_eq!(
        seen.iter().filter(|q| q["method"] == "turn.start").count(),
        1
    );
    let sent = |m: &str| seen.iter().find(|q| q["method"] == m).unwrap()["params"].clone();
    assert_eq!(sent("turn.start")["until_field"], "type=result");
    let reply = sent("turn.reply");
    assert_eq!(reply["payload"]["response"]["request_id"], id);
    assert!(reply.get("expect_seq").is_none());
    Ok(())
}

#[test]
fn claude_prompt_needs_a_session() -> Result {
    let mut c = claude::Claude::default();
    let prompt =
        json!({"id":2,"method":"session/prompt","params":{"prompt":[{"type":"text","text":"hi"}]}});
    let claude::Request::Local(answer) = c.request(&prompt)? else {
        panic!("a prompt ran without a session");
    };
    assert_eq!(answer["error"]["message"], "unknown session");
    Ok(())
}

#[test]
fn claude_turn_limit_fails_on_both_surfaces() -> Result {
    let limit = json!({"type":"result","subtype":"error_max_turns","is_error":true,"stop_reason":"tool_use"});
    let end = super::super::wire::End::parse(&json!({"until_field":"type=result"}), &[])?;
    assert_eq!(end.terminal(&limit), Some("failed"));
    let mut c = claude_session()?;
    let out = c.inbound(&limit, &json!(2))?;
    let claude::Out::Done(answer) = &out[0] else {
        panic!("no answer");
    };
    assert_eq!(answer["error"]["message"], "guest turn limit reached");
    Ok(())
}

#[test]
fn claude_late_answer_leaves_the_next_prompt_alone() -> Result {
    // Both turns carry the same guest request id, as if Claude reused it.
    let ask = recorded("allow")[1].clone();
    let done =
        json!({"type":"result","subtype":"success","is_error":false,"stop_reason":"end_turn"});
    let turns = Arc::new(Mutex::new(0));
    let replies = Arc::new(Mutex::new(vec![]));
    let (answered, wait) = mpsc::sync_channel::<()>(1);
    let wait = Arc::new(Mutex::new(wait));
    let log = replies.clone();
    let dial: Dial = Arc::new(move || {
        let (a, b) = UnixStream::pair()?;
        let (ask, done, turns) = (ask.clone(), done.clone(), turns.clone());
        let (log, answered, wait) = (log.clone(), answered.clone(), wait.clone());
        thread::spawn(move || -> Result {
            let mut reader = BufReader::new(b);
            let q = frame(&mut reader, MAX * 2)?.unwrap();
            let out = reader.get_mut();
            match q["method"].as_str().unwrap() {
                "venue.status" => write_line(out, &json!({"rpc_only":true})),
                "seat.status" => write_line(
                    out,
                    &json!({"id":"test","phase":"running","mode":"rpc","agent":"claude","incarnation":"i-1"}),
                ),
                "turn.start" => {
                    let mut n = turns.lock().unwrap();
                    *n += 1;
                    write_line(
                        out,
                        &json!({"turn_id":format!("t-{n}"),"seat":"test","incarnation":"i-1"}),
                    )
                }
                "turn.reply" => {
                    log.lock().unwrap().push(q["params"].clone());
                    write_line(out, &json!({"turn_id":"t-2","seq":3}))?;
                    answered.send(()).map_err(|_| bad())
                }
                "turn.subscribe" => {
                    let turn = q["params"]["turn_id"].clone();
                    let delta = |seq: u64, data: &Value| json!({"turn_id":turn,"event":"turn.delta","seq":seq,"direction":"in","data":data});
                    write_line(out, &delta(1, &ask))?;
                    if turn == "t-2" {
                        wait.lock().unwrap().recv().map_err(|_| bad())?;
                    }
                    write_line(out, &delta(2, &done))?;
                    write_line(
                        out,
                        &json!({"turn_id":turn,"event":"turn.completed","seq":3,"incarnation":"i-1","seat":"test"}),
                    )
                }
                _ => Err(bad()),
            }
        });
        Ok(a)
    });
    let mut bridge = Bridge {
        opts: Options {
            seat: "test".into(),
            dirty: true,
            ..Default::default()
        },
        dial,
        inc: None,
        checked: false,
        unconfirmed: false,
        adapter: None,
    };
    let (tx, rx) = mpsc::sync_channel(8);
    let client = tx.clone();
    let send = move |v: Value| client.send(Event::Input(Ok(Some(v)))).map_err(|_| bad());
    send(json!({"jsonrpc":"2.0","id":1,"method":"session/new","params":{"mcpServers":[]}}))?;
    let close = tx.clone();
    let (mut session, mut asked, mut got) = (Value::Null, vec![], vec![]);
    let prompt = |id: u64, s: &Value| json!({"jsonrpc":"2.0","id":id,"method":"session/prompt","params":{"sessionId":s,"prompt":[{"type":"text","text":"go"}]}});
    let allow = |id: &Value| json!({"jsonrpc":"2.0","id":id,"result":{"outcome":{"outcome":"selected","optionId":"allow"}}});
    bridge.run(rx, tx, &mut |v| {
        got.push(v.clone());
        if v["id"] == 1 {
            session = v["result"]["sessionId"].clone();
            send(prompt(2, &session))?;
        } else if v["method"] == "session/request_permission" {
            asked.push(v["id"].clone());
            // The first is left unanswered until its turn is over.
            if asked.len() == 2 {
                send(allow(&v["id"]))?;
            }
        } else if v["id"] == 2 {
            send(allow(&asked[0]))?;
            send(prompt(3, &session))?;
        } else if v["id"] == 3 {
            close.send(Event::Input(Ok(None))).map_err(|_| bad())?;
        }
        Ok(())
    })?;
    assert_ne!(asked[0], asked[1]);
    assert!(got.iter().all(|v| v.get("error").is_none()), "{got:?}");
    assert_eq!(got.last().unwrap()["result"]["stopReason"], "end_turn");
    let replies = replies.lock().unwrap();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["turn_id"], "t-2");
    Ok(())
}

#[test]
fn another_incarnation_is_refused() {
    let (mut bridge, seen) = start_bridge(vec![]);
    bridge.opts.incarnation = Some("i-other".into());
    assert!(bridge.start(&prompt()).is_err());
    assert!(seen.lock().unwrap().is_empty(), "no turn was started");
}
#[test]
fn codex_frames_belong_to_the_current_turn() -> Result {
    let mut c = codex::Codex::default();
    let key = json!(2);
    let ack = |c: &mut codex::Codex, q: &Value, result: Value| -> Result {
        let claude::Request::Turn(turn) = c.request(q)? else {
            panic!("no turn");
        };
        c.inbound(&json!({"id":turn["expect_id"],"result":result}), &json!(2))?;
        Ok(())
    };
    ack(&mut c, &json!({"id":1,"method":"session/new"}), json!({"thread":{"id":"th"}}))?;
    let prompt = json!({"id":2,"method":"session/prompt","params":{"sessionId":"th","prompt":[{"type":"text","text":"hi"}]}});
    let ask = |id: u64, turn: &str| json!({"id":id,"method":"item/fileChange/requestApproval","params":{"threadId":"th","turnId":turn,"itemId":"f"}});
    let delta = |turn: &str| json!({"method":"item/agentMessage/delta","params":{"threadId":"th","turnId":turn,"delta":"x"}});
    let item = |turn: &str, path: &str| {
        json!({"method":"item/started","params":{"threadId":"th","turnId":turn,
            "item":{"type":"fileChange","id":"f","changes":[{"path":path}]}}})
    };
    let refused = |out: Vec<claude::Out>| matches!(&out[..], [claude::Out::Refuse(_)]);
    // Before the guest accepts the start, nothing belongs to it.
    let claude::Request::Turn(turn) = c.request(&prompt)? else {
        panic!("no turn");
    };
    assert!(refused(c.inbound(&ask(1, "u1"), &key)?));
    assert!(c.inbound(&delta("u1"), &key)?.is_empty());
    c.inbound(&json!({"id":turn["expect_id"],"result":{"turn":{"id":"u1"}}}), &key)?;
    assert!(refused(c.inbound(&ask(2, "u0"), &key)?));
    assert!(c.inbound(&delta("u0"), &key)?.is_empty());
    assert!(c.inbound(&item("u1", "/work/first"), &key)?.len() == 1);
    let out = c.inbound(&ask(3, "u1"), &key)?;
    let [claude::Out::Ask(open, _)] = &out[..] else {
        panic!("no question");
    };
    let late = json!({"id":open,"result":{"outcome":{"outcome":"selected","optionId":"allow"}}});
    c.inbound(
        &json!({"method":"turn/completed","params":{"threadId":"th","turn":{"id":"u1","status":"completed"}}}),
        &key,
    )?;
    // The next prompt inherits neither the question nor the file change.
    ack(&mut c, &prompt, json!({"turn":{"id":"u2"}}))?;
    assert_eq!(c.answer(&late)?, None);
    let resolved = json!({"method":"serverRequest/resolved","params":{"threadId":"th","requestId":3}});
    assert!(c.inbound(&resolved, &key)?.is_empty());
    assert!(refused(c.inbound(&ask(4, "u1"), &key)?));
    assert!(c.inbound(&item("u1", "/work/stale"), &key)?.is_empty());
    let out = c.inbound(&ask(5, "u2"), &key)?;
    let [claude::Out::Ask(asked, question)] = &out[..] else {
        panic!("no question");
    };
    assert_eq!(question["params"]["toolCall"]["title"], "file change");
    // The guest can still withdraw its own open request.
    let resolved = json!({"method":"serverRequest/resolved","params":{"threadId":"th","requestId":5}});
    let out = c.inbound(&resolved, &key)?;
    assert!(matches!(&out[..], [claude::Out::Withdraw(k)] if k == asked));
    Ok(())
}

#[test]
fn the_advertised_agents_are_the_harnesses() {
    assert!(AGENTS.iter().all(|a| crate::harness(a)));
}

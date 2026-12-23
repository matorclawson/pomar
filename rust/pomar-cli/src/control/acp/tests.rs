use super::*;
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
            timeout: Some(4500),
            ..Default::default()
        };
        let mut bridge = Bridge {
            opts,
            dial,
            inc: None,
            checked: false,
            unconfirmed: false,
        };
        let (tx, rx) = mpsc::sync_channel(8);
        let (out, read) = mpsc::channel();
        let send = tx.clone();
        let client = thread::spawn(move || {
            bridge.run(rx, send, &mut |v| out.send(v.clone()).map_err(|_| bad()))
        });
        let input = |v| tx.send(Event::Input(Ok(Some(v)))).unwrap();
        let receive = || read.recv_timeout(Duration::from_secs(6)).unwrap();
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
            b.set_read_timeout(Some(Duration::from_secs(4)))?;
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
                    let until = Instant::now() + Duration::from_secs(4);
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
        let until = Instant::now() + Duration::from_secs(4);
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
    assert_eq!(bridge.start(&prompt())?, "t-1");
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

#[test]
fn another_incarnation_is_refused() {
    let (mut bridge, seen) = start_bridge(vec![]);
    bridge.opts.incarnation = Some("i-other".into());
    assert!(bridge.start(&prompt()).is_err());
    assert!(seen.lock().unwrap().is_empty(), "no turn was started");
}

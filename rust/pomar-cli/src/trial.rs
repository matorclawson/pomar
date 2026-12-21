use super::*;
use pomar_frame::*;
use std::{io::IsTerminal, os::unix::net::UnixStream, thread};
pub const HEADER:&str="schema,harness,grant_ms,proxy_roundtrip_ms,resize_ms,detach_5s_reconstruct_ms,teardown_ms,guestd_peak_rss_kib,uid1000_remaining";
pub fn state(d: &Path, i: &str, phase: &str) -> Result<Value> {
    owner::private(d)?;
    ensure(valid(i), "invalid incarnation")?;
    let id = read(&d.join("rust-trial.json"))?;
    let st = read(&d.join(format!("vm-status-{i}.json")))?;
    ensure(
        id["incarnation"] == i
            && field(&id, "environment")?.starts_with("trial-")
            && harness(field(&id, "agent")?)
            && ["environment", "session", "incarnation"]
                .iter()
                .all(|k| id[k] == st[k] && id[k].as_str().is_some_and(valid))
            && st["phase"] == phase
            && st["vm_stopped"] == if phase == "stopped" { "true" } else { "false" },
        "stale or inactive trial",
    )?;
    Ok(id)
}
fn dial(d: &Path, id: &Value) -> Result<(UnixStream, Seat)> {
    let wire = pomar_local::dial(&d.join("agent.sock"), pomar_local::effective_uid())
        .map_err(io::Error::other)?;
    let i = field(id, "incarnation")?;
    ensure(state(d, i, "running")? == *id, "seat changed")?;
    Ok((
        wire,
        Seat::new(field(id, "environment")?, field(id, "session")?, i)?,
    ))
}
fn wait(w: &mut UnixStream, want: u8) -> Result<Vec<u8>> {
    let mut snapshot = false;
    let start = Instant::now();
    for _ in 0..512 {
        ensure(start.elapsed() < Duration::from_secs(10), "probe timeout")?;
        let f = read_frame(w, Version::V2).map_err(io::Error::other)?;
        match f.kind {
            DATA => snapshot |= !f.payload.is_empty(),
            STATE => (),
            PRESENCE if want == CONTROL => (),
            k if k == want && (k != PRESENCE || snapshot) => return Ok(f.payload),
            _ => break,
        }
    }
    Err(io::Error::other("unexpected probe response"))
}
fn join(d: &Path, id: &Value, epoch: u64) -> Result<UnixStream> {
    let (mut w, seat) = dial(d, id)?;
    w.set_read_timeout(Some(Duration::from_secs(8)))?;
    w.set_write_timeout(Some(Duration::from_secs(5)))?;
    w.write_all(seat.preface())?;
    let p = read_presence(&wait(&mut w, PRESENCE)?);
    let m = p.message;
    ensure(
        !p.bad_field
            && m.session == seat.session()
            && m.controller.is_empty()
            && m.epoch == epoch
            && !m.you.is_empty()
            && m.viewers == Some(vec![m.you]),
        "requires an idle fresh trial",
    )?;
    Ok(w)
}
fn control(w: &mut UnixStream, op: &str, event: &str, epoch: u64) -> Result {
    write_meta(
        w,
        &Message::Control(ControlMsg {
            op: op.into(),
            epoch,
            ..Default::default()
        }),
    )
    .map_err(io::Error::other)?;
    let a = read_control(&wait(w, CONTROL)?);
    ensure(
        !a.bad_field
            && a.message.op.is_empty()
            && a.message.event == event
            && a.message.epoch == epoch + 1,
        "controller transition refused",
    )
}
fn probe(d: &Path, id: &Value) -> Result {
    let t = Instant::now();
    let mut w = join(d, id, 1)?;
    control(&mut w, "take", "granted", 1)?;
    let grant = t.elapsed().as_nanos() as u64;
    let t = Instant::now();
    let (c, r) = seat::dimensions().unwrap_or((80, 24));
    write_frame(&mut w, RESIZE, &resize_payload(c, r)).map_err(io::Error::other)?;
    control(&mut w, "release", "released", 2)?;
    let resize = t.elapsed().as_nanos() as u64;
    write_frame(&mut w, CLOSE, &[]).map_err(io::Error::other)?;
    drop(w);
    thread::sleep(Duration::from_secs(5));
    let t = Instant::now();
    let mut w = join(d, id, 3)?;
    let reconnect = t.elapsed().as_nanos() as u64;
    write_frame(&mut w, CLOSE, &[]).map_err(io::Error::other)?;
    save(
        &d.join("timings.json"),
        &json!({"id":id,"grant":grant,"resize":resize,"reconnect":reconnect}),
    )
}
pub fn receipt(d: &Path, i: &str) -> Result<String> {
    let id = state(d, i, "stopped")?;
    let t = read(&d.join("timings.json"))?;
    let g = read(&d.join("metrics/trial.json"))?;
    ensure(
        read(&d.join("attached.json"))? == id
            && t["id"] == id
            && g["remaining"].as_u64() == Some(0),
        "missing controller, identity mismatch or surviving workers",
    )?;
    let n = |v: &Value| {
        v.as_u64()
            .filter(|n| *n > 0)
            .ok_or_else(|| io::Error::other("invalid measurement"))
    };
    let ms = |v: &Value| n(v).map(|n| format!("{}.{:06}", n / 1000000, n % 1000000));
    Ok(format!(
        "Pomar-Delta-v2,{},{},{},{},{},{},{},0",
        field(&id, "agent")?,
        ms(&t["grant"])?,
        ms(&g["proxy_ns"])?,
        ms(&t["resize"])?,
        ms(&t["reconnect"])?,
        ms(&g["teardown_ns"])?,
        n(&g["peak"])?
    ))
}
pub fn action(op: &str, d: &Path, i: &str, view: bool) -> Result {
    if op == "receipt" {
        println!("{HEADER}\n{}", receipt(d, i)?);
        return Ok(());
    }
    if op == "status" {
        owner::private(d)?;
        ensure(valid(i), "invalid incarnation")?;
        let st = read(&d.join(format!("vm-status-{i}.json")))?;
        ensure(
            st["incarnation"] == i && valid(field(&st, "phase")?),
            "stale status",
        )?;
        println!(
            "{}",
            json!({"denied_hosts":proxy::denied(d),"phase":st["phase"],"stopped":st["vm_stopped"]=="true"})
        );
        return Ok(());
    }
    let id = state(d, i, "running")?;
    match op {
        "probe" => probe(d, &id),
        "attach" => {
            ensure(
                io::stdin().is_terminal() && io::stdout().is_terminal(),
                "interactive terminal required",
            )?;
            let (w, s) = dial(d, &id)?;
            let detached = seat::attach(w, s, view, &mut io::stdout().lock())?;
            let p = d.join("attached.json");
            if !view {
                // A relay EOF alone cannot attest a successful harness exit.
                if !detached {
                    save(&d.join("remote-close.json"), &id)?;
                }
                if p.exists() {
                    ensure(read(&p)? == id, "identity changed")?
                } else {
                    save(&p, &id)?
                }
            }
            Ok(())
        }
        "stop" => save(&d.join("stop"), &Value::Null),
        _ => Err(io::Error::other("unknown seat operation")),
    }
}

#[test]
fn receipt_requires_identity_and_stop() -> Result {
    let d = std::env::temp_dir()
        .canonicalize()?
        .join(format!("pomar-evidence-{}", std::process::id()));
    owner::mkdir(&d)?;
    owner::mkdir(&d.join("metrics"))?;
    let id = json!({"agent":"codex","environment":"trial-one","session":"s","incarnation":"v"});
    save(&d.join("rust-trial.json"), &id)?;
    save(&d.join("attached.json"), &id)?;
    save(
        &d.join("timings.json"),
        &json!({"id":id,"grant":100,"resize":1,"reconnect":10}),
    )?;
    let path = d.join("metrics/trial.json");
    save(
        &path,
        &json!({"peak":600,"teardown_ns":12,"proxy_ns":17,"remaining":0,"extra":"PRIVATE"}),
    )?;
    assert!(receipt(&d, "v").is_err());
    let mut st = id.clone();
    st["phase"] = json!("stopped");
    st["vm_stopped"] = json!("true");
    save(&d.join("vm-status-v.json"), &st)?;
    assert_eq!(
        receipt(&d, "v")?,
        "Pomar-Delta-v2,codex,0.000100,0.000017,0.000001,0.000010,0.000012,600,0"
    );
    assert!(receipt(&d, "old").is_err());
    fs::remove_file(&path)?;
    save(
        &path,
        &json!({"peak":600,"teardown_ns":12,"proxy_ns":17,"remaining":1}),
    )?;
    assert!(receipt(&d, "v").is_err());
    fs::remove_dir_all(d)
}

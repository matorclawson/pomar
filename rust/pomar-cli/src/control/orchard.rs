//! Opt-in, same-user RPC-only controls. No background service or credentials.
use super::*;
const SCHEMA: &str = "pomar.orchard/v1";

pub(super) fn scope(p: &Value, r: &Value) -> Result {
    ensure(
        field(p, "name")? == field(r, "id")?
            && field(p, "session")? == field(r, "session")?
            && p.get("incarnation") == Some(&r["incarnation"])
            && p["phase"] == r["phase"]
            && p["agent"] == r["agent"],
        "stale seat",
    )
}
fn card(r: &Value, busy: bool, blocked: bool) -> Value {
    json!({"name":r["id"],"session":r["session"],"agent":r["agent"],"phase":r["phase"],
        "incarnation":r["incarnation"],"clean":r["clean"],"recovered":r["recovered"]==true,
        "busy":busy,"restart":blocked,"memory":r["memory"],"cpus":r["cpus"]})
}
fn turn(t: &Value) -> Value {
    json!({"turn":t["turn_id"],"name":t["seat"],"incarnation":t["incarnation"],"status":t["status"],"seq":t["seq"],"teardown":t["teardown"]})
}
fn check_turn(p: &Value, t: &Value) -> Result {
    ensure(
        field(p, "name")? == field(t, "seat")?
            && field(p, "turn")? == field(t, "turn_id")?
            && field(p, "incarnation")? == field(t, "incarnation")?,
        "stale turn",
    )
}
fn approved(p: &Value) -> Result {
    let profile = &p["profile"];
    ensure(
        profile.is_object()
            && profile.to_string().len() <= 65536
            && matches!(profile["agent"].as_str(), Some("agy" | "claude" | "codex"))
            && p["confirm"] == profile["agent"],
        "profile not confirmed",
    )
}
impl Hub {
    pub(super) fn orchard(self: &Arc<Self>, p: &Value) -> Result<Value> {
        ensure(
            env::var("POMAR_ORCHARD").as_deref() == Ok("1") && p["schema"] == SCHEMA,
            "orchard disabled",
        )?;
        let op = field(p, "op")?;
        let venue = self
            .venue_id()
            .ok_or_else(|| io::Error::other("unidentified venue"))?;
        let v = persistent::open()?;
        ensure(
            v.rpc_only()
                && v.policy["venue_id"] == venue
                && self.home.parent() == Some(v.root.as_path()),
            "wrong RPC venue",
        )?;
        drop(v);
        let generation = self.state.lock().unwrap().orchard_instance.clone();
        ensure(!self.stopping.load(Ordering::Acquire), "daemon stopping")?;
        let data = if op == "list" {
            let rows = seats()?;
            let s = self.state.lock().unwrap();
            let cards: Vec<_> = rows
                .iter()
                .map(|r| {
                    let name = r["id"].as_str().unwrap_or_default();
                    card(
                        r,
                        s.busy.contains(name),
                        s.blocked.get(name).is_some_and(|i| r["incarnation"] == *i),
                    )
                })
                .collect();
            // Only a turn of the seat's current machine can be read or acted on.
            let turns: Vec<_> = s
                .turns
                .iter()
                .map(|t| {
                    let mut v = turn(t);
                    v["readable"] = json!(rows
                        .iter()
                        .any(|r| r["id"] == t["seat"] && r["incarnation"] == t["incarnation"]));
                    v
                })
                .collect();
            json!({"seats":cards,"turns":turns})
        } else {
            ensure(
                p["venue"] == venue && p["generation"] == generation,
                "refresh required",
            )?;
            self.orchard_action(op, p)?
        };
        Ok(json!({"schema":SCHEMA,"venue":venue,"generation":generation,"op":op,"data":data}))
    }
    fn orchard_action(self: &Arc<Self>, op: &str, p: &Value) -> Result<Value> {
        let name = field(p, "name")?;
        persistent::name(name)?;
        if op == "create" {
            approved(p)?;
            self.state.lock().unwrap().enter(name)?;
            let result = persistent::provision(name, p["profile"].clone(), p["venue"].as_str());
            self.state.lock().unwrap().leave(name);
            return result.map(|r| card(&r, false, false));
        }
        if op == "retire" {
            ensure(p["confirm"] == name, "confirm seat removal")?;
            self.state.lock().unwrap().enter(name)?;
            let result = (|| {
                let v = persistent::open()?;
                if v.policy["venue_id"] == p["venue"] && persistent::finish_removal(&v, name)? {
                    return Ok(json!({"removed":true}));
                }
                let (dir, r) = persistent::current(&v, name)?;
                scope(p, &r)?;
                ensure(
                    v.policy["venue_id"] == p["venue"]
                        && r["phase"] == "stopped"
                        && (r.get("incarnation").is_none() || r["clean"] == true)
                        && r.get("refresh").is_none()
                        && r.get("recovery_pending").is_none(),
                    "removal refused",
                )?;
                let _guard = recovery::exclusive(File::open(&dir)?)?;
                persistent::disk(&dir, &r)?;
                let _img = recovery::exclusive(owner::input(&dir.join("workspace.ext4"))?)?;
                persistent::remove(&v, name, r)?;
                Ok(json!({"removed":true}))
            })();
            self.state.lock().unwrap().leave(name);
            return result;
        }
        let (_, r) = persistent::current(&persistent::open()?, name)?;
        scope(p, &r)?;
        let mut q = json!({"name":name,"orchard_scope":p});
        if !r["incarnation"].is_null() {
            q["incarnation"] = r["incarnation"].clone();
        }
        match op {
            "wake" | "switch" => {
                ensure(r["phase"] == "stopped", "park first")?;
                if op == "switch" {
                    approved(p)?;
                }
                q["mode"] = json!("rpc");
                if let Some(c) = p.get("credential") {
                    ensure(valid(field(p, "credential")?), "credential ID required")?;
                    q["cred"] = c.clone();
                }
                Ok(card(&self.lifecycle("seat.wake", &q, false)?, false, false))
            }
            "park" | "recover" => {
                ensure(
                    r["phase"] == if op == "park" { "running" } else { "uncertain" },
                    "phase changed",
                )?;
                Ok(card(
                    &self.lifecycle(
                        if op == "park" {
                            "seat.park"
                        } else {
                            "seat.recover"
                        },
                        &q,
                        false,
                    )?,
                    false,
                    false,
                ))
            }
            "diff" => {
                let patch = self.lifecycle("seat.diff", &q, false)?;
                let hex = field(&patch, "patch_hex").unwrap_or("");
                ensure(hex.len() <= 524288, "use CLI for large diff")?;
                Ok(patch)
            }
            "start" => {
                ensure(
                    r["phase"] == "running" && valid(field(p, "key")?),
                    "start requires running seat and unique key",
                )?;
                q["seat"] = json!(name);
                q["payload"] = p["payload"].clone();
                q["idempotency_key"] = p["key"].clone();
                if let Some(selector) = p.get("until") {
                    q["until_field"] = selector.clone();
                }
                let t = self.start(&q)?;
                ensure(t["incarnation"] == r["incarnation"], "stale turn")?;
                Ok(turn(&t))
            }
            "cancel" | "frames" | "reply" => {
                let id = field(p, "turn")?;
                let t = {
                    let s = self.state.lock().unwrap();
                    let t = s.find(id)?;
                    check_turn(p, t)?;
                    if op == "cancel" {
                        ensure(active(t), "already ended")?;
                        s.cancels
                            .get(id)
                            .ok_or_else(|| io::Error::other("not active"))?
                            .store(true, Ordering::Release);
                        return Ok(json!({"requested":true}));
                    }
                    summary(t)
                };
                if op == "frames" {
                    let offset = num(p, "offset", 0, wire::LIMIT as u64)?;
                    let mut f = owner::input(&self.journal(&t)?)?;
                    io::Seek::seek(&mut f, io::SeekFrom::Start(offset))?;
                    return page(&mut BufReader::new(f), id, offset, &t);
                }
                let seq = num(p, "seq", 0, u64::MAX)?;
                ensure(seq > 0 && active(&t), "stale reply")?;
                let (reply, ack) =
                    wire::Reply::parse(&json!({"expect_seq":seq,"payload":p["payload"]}))?;
                {
                    let s = self.state.lock().unwrap();
                    let live = s.find(id)?;
                    check_turn(p, live)?;
                    ensure(active(live), "already ended")?;
                    s.replies
                        .get(id)
                        .ok_or_else(|| io::Error::other("turn ended"))?
                        .try_send(reply)
                        .map_err(|_| io::Error::other("reply pending"))?;
                }
                Ok(
                    json!({"seq":ack.recv_timeout(Duration::from_secs(10)).map_err(|_|io::Error::other("reply unknown"))??}),
                )
            }
            _ => Err(io::Error::other("unknown action")),
        }
    }
}
// Offset is local to this immutable journal. Never return outgoing prompt bodies.
fn page(reader: &mut impl BufRead, id: &str, mut offset: u64, t: &Value) -> Result<Value> {
    let mut frames = vec![];
    let mut size = 0;
    for _ in 0..64 {
        let mut line = Vec::new();
        let n = reader
            .by_ref()
            .take((rpc_call::MAX_LINE * 2) as u64)
            .read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        if !line.ends_with(b"\n") {
            ensure(active(t) && n < rpc_call::MAX_LINE * 2, "invalid journal")?;
            break;
        }
        if size + n > 524288 {
            break;
        }
        let v: Value = serde_json::from_slice(&line).map_err(io::Error::other)?;
        ensure(
            v["turn_id"] == id
                && v["seq"].is_u64()
                && matches!(v["direction"].as_str(), Some("in" | "out")),
            "journal scope",
        )?;
        frames.push(
            json!({"seq":v["seq"],"body":if v["direction"]=="in"{&v["data"]}else{&Value::Null}}),
        );
        offset += n as u64;
        size += n;
    }
    Ok(json!({"frames":frames,"offset":offset,"turn":turn(t)}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guards() -> Result {
        let r = json!({"id":"demo","session":"s1","agent":"agy","incarnation":"i1","phase":"running","credential":"SECRET"});
        let c = card(&r, false, false);
        scope(&c, &r)?;
        assert!(!c.to_string().contains("SECRET"));
        for k in ["name", "session", "incarnation", "phase", "agent"] {
            let mut x = c.clone();
            x[k] = json!("stale");
            assert!(scope(&x, &r).is_err())
        }
        let mut p = json!({"profile":{"agent":"codex"},"confirm":"claude"});
        assert!(approved(&p).is_err());
        p["confirm"] = json!("codex");
        approved(&p)?;
        Ok(())
    }
    #[test]
    fn private_pages() -> Result {
        let t = json!({"turn_id":"t","status":"running"});
        let data=b"{\"turn_id\":\"t\",\"seq\":1,\"direction\":\"out\",\"data\":\"SECRET\"}\n{\"turn_id\":\"t\",\"seq\":2,\"direction\":\"in\",\"data\":{}}\n{";
        let a = page(&mut &data[..], "t", 0, &t)?;
        assert_eq!(a["offset"], (data.len() - 1) as u64);
        assert_eq!(a["frames"].as_array().unwrap().len(), 2);
        assert!(!a.to_string().contains("SECRET"));
        assert!(page(&mut &data[..], "wrong", 0, &t).is_err());
        Ok(())
    }
}

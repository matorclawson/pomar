//! A read-only `pomar.incident/v2` view of a persisted turn. It states only what
//! the turn's record establishes; anything else stays absent.
use super::*;

/// Marks a turn record whose outcome was classified well enough to project.
/// Records from older daemons read every unfailed ending as `completed`.
pub(super) const RECORDED: &str = "incident";

/// The provider's word for `completed` and `failed`, the engine's for
/// `cancelled` and `timed_out`. A lost connection, a restart or a refused start
/// establishes none of them.
fn terminal(t: &Value) -> Option<&'static str> {
    match t["status"].as_str()? {
        "completed" => Some("completed"),
        "failed" if t["reason"] == "provider_error" => Some("failed"),
        "cancelled" => Some("cancelled"),
        "timed_out" => Some("timed_out"),
        _ => None,
    }
}

/// The snapshot of turn `t` in `venue`. Facts are only ever appended, so a
/// later snapshot extends an earlier one. Nothing records when a fact was
/// observed or whether a confirmed stop was clean, so neither is claimed.
pub(super) fn project(venue: &str, t: &Value) -> Result<Value> {
    ensure(t[RECORDED] == 2, "unavailable")?;
    let unconfirmed = (t["teardown"] == "uncertain").then_some("unconfirmed");
    let events: Vec<Value> = ["start"]
        .into_iter()
        .chain(unconfirmed)
        .chain(terminal(t))
        .enumerate()
        .map(|(i, kind)| json!({"seq":i+1,"at_ms":null,"kind":kind}))
        .collect();
    Ok(json!({
        "schema":"pomar.incident/v2",
        "venue":venue,
        "seat":t["seat"],
        "incarnation":t["incarnation"],
        "turn":t["turn_id"],
        "cursor":events.len(),
        "events":events,
    }))
}

#[test]
fn a_record_projects_only_what_it_establishes() -> Result {
    let kinds = |status: &str, reason: Option<&str>, teardown: Option<&str>| -> Result<Vec<Value>> {
        let t = json!({RECORDED:2,"status":status,"reason":reason,"teardown":teardown,
            "seat":"s","incarnation":"i-a","turn_id":"t-a"});
        Ok(project("v-0123456789abcdef", &t)?["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["kind"].clone())
            .collect())
    };
    assert_eq!(kinds("running", None, None)?, ["start"]);
    assert_eq!(kinds("completed", None, None)?, ["start", "completed"]);
    assert_eq!(
        kinds("failed", Some("provider_error"), None)?,
        ["start", "failed"]
    );
    for reason in [
        "peer_eof",
        "daemon_restart",
        "journal_sync",
        "start_refused",
        "unfinished_turn",
    ] {
        assert_eq!(kinds("failed", Some(reason), None)?, ["start"]);
    }
    assert_eq!(
        kinds("cancelled", None, Some("stopped"))?,
        ["start", "cancelled"]
    );
    assert_eq!(
        kinds("timed_out", None, Some("uncertain"))?,
        ["start", "unconfirmed", "timed_out"]
    );
    let old = json!({"status":"completed","seat":"s","incarnation":"i-a","turn_id":"t-a"});
    assert!(project("v-0123456789abcdef", &old).is_err());
    Ok(())
}

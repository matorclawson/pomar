//! A read-only `pomar.incident/v2` view of a persisted turn. It states only what
//! the turn's record establishes; anything else stays absent.
use super::*;

/// A turn record's facts, in the order they were observed. Records from older
/// daemons have none.
pub(super) const FACTS: &str = "incident";

/// The terminal fact a finished turn establishes. `completed` and `failed` are
/// the provider's word, so its terminal frame must be bound to the turn;
/// `cancelled` and `timed_out` are the engine's. A lost connection, a restart
/// or a refused start establishes none of them.
pub(super) fn terminal(status: &str, reason: Option<&str>, bound: bool) -> Option<&'static str> {
    match status {
        "completed" if bound => Some("completed"),
        "failed" if bound && reason == Some("provider_error") => Some("failed"),
        "cancelled" => Some("cancelled"),
        "timed_out" => Some("timed_out"),
        _ => None,
    }
}

/// The snapshot of turn `t` in `venue`: its stored facts, numbered. Nothing
/// records when one was observed or whether a confirmed stop was clean, so
/// neither is claimed.
pub(super) fn project(venue: &str, t: &Value) -> Result<Value> {
    let facts = t[FACTS]
        .as_array()
        .ok_or_else(|| io::Error::other("unavailable"))?;
    let events: Vec<Value> = facts
        .iter()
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
fn only_authority_makes_a_terminal_fact() {
    assert_eq!(terminal("completed", None, true), Some("completed"));
    assert_eq!(
        terminal("failed", Some("provider_error"), true),
        Some("failed")
    );
    assert_eq!(terminal("completed", None, false), None);
    assert_eq!(terminal("failed", Some("provider_error"), false), None);
    for reason in [
        "peer_eof",
        "daemon_restart",
        "journal_sync",
        "start_refused",
        "unfinished_turn",
    ] {
        assert_eq!(terminal("failed", Some(reason), true), None);
    }
    for engine in ["cancelled", "timed_out"] {
        assert_eq!(terminal(engine, None, false), Some(engine));
    }
    assert_eq!(terminal("running", None, false), None);
    let old = json!({"status":"completed","seat":"s","incarnation":"i-a","turn_id":"t-a"});
    assert!(project("v-0123456789abcdef", &old).is_err());
}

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

/// The fact standing for the inbound frames a journal holds: how many complete
/// lines, and the frame number of the last. Outbound lines and a torn tail do
/// not count. A complete line that cannot be read makes coverage unknown.
pub(super) fn frames(journal: &[u8]) -> Result<Option<Value>> {
    let (mut count, mut last) = (0u64, 0u64);
    for line in journal
        .split_inclusive(|b| *b == b'\n')
        .filter(|line| line.ends_with(b"\n"))
    {
        let entry: Value = serde_json::from_slice(line)?;
        if entry["direction"] == "in" {
            count += 1;
            last = entry["seq"]
                .as_u64()
                .ok_or_else(|| io::Error::other("invalid frame"))?;
        }
    }
    Ok((count > 0).then(|| json!({"count":count,"frame":last})))
}

/// The snapshot of turn `t` in `venue`: its stored facts, numbered. Nothing
/// records when one was observed or whether a confirmed stop was clean, so
/// neither is claimed.
pub(super) fn project(venue: &str, t: &Value) -> Result<Value> {
    let facts = t[FACTS]
        .as_array()
        .ok_or_else(|| io::Error::other("unavailable"))?;
    // Consecutive frames are compacted to the newest, under its own number.
    let mut seq = 0;
    let events: Vec<Value> = facts
        .iter()
        .map(|fact| match fact["frame"].as_u64() {
            Some(frame) => {
                seq += fact["count"].as_u64().unwrap_or(1);
                json!({"seq":seq,"at_ms":null,"kind":"frame","frame":frame})
            }
            None => {
                seq += 1;
                json!({"seq":seq,"at_ms":null,"kind":fact})
            }
        })
        .collect();
    Ok(json!({
        "schema":"pomar.incident/v2",
        "venue":venue,
        "seat":t["seat"],
        "incarnation":t["incarnation"],
        "turn":t["turn_id"],
        "cursor":seq,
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

#[test]
fn saved_inbound_frames_are_compacted_under_their_numbers() -> Result {
    let journal = b"{\"seq\":1,\"direction\":\"out\"}\n{\"seq\":2,\"direction\":\"in\"}\n{\"seq\":3,\"direction\":\"out\"}\n{\"seq\":4,\"direction\":\"in\"}\n{\"seq\":5,\"direction\":\"in\"";
    let saved = frames(journal)?.unwrap();
    assert_eq!(saved, json!({"count":2,"frame":4}));
    let t = json!({FACTS:["start", saved, "completed"],"seat":"s","incarnation":"i-a","turn_id":"t-a"});
    let seen = project("v-0123456789abcdef", &t)?;
    assert_eq!(seen["cursor"], 4);
    assert_eq!(
        seen["events"][1],
        json!({"seq":3,"at_ms":null,"kind":"frame","frame":4})
    );
    assert_eq!(seen["events"][2]["seq"], 4);
    assert!(frames(b"{\"seq\":1,\"direction\":\"out\"}\n")?.is_none());
    assert!(frames(b"not json\n").is_err());
    Ok(())
}

//! ACP to the Codex app-server protocol, on the host. Frame shapes follow the
//! schema codex-cli 0.167.1 generates; no live guest turn has used them.
//! A bridge offers one session, which is one Codex thread.
use super::claude::{content, ok, Out, Request};
use super::*;

const PERMISSION: &str = "pomar-permission-";

#[derive(Default)]
pub(in super::super) struct Codex {
    thread: Option<String>,
    // Our id of the thread or turn start whose answer is awaited.
    starting: Option<String>,
    turn: Option<String>,
    // Approval requests awaiting the client: our ACP id to Codex's request id.
    asked: BTreeMap<String, Value>,
    issued: u64,
    // File changes in progress. Their approval request names no file.
    edits: BTreeMap<String, Value>,
}
impl Codex {
    // The guest process outlives a bridge, so our ids must not repeat within a
    // turn's journal; a fresh one per start is enough.
    fn start(&mut self) -> Result<String> {
        let id = persistent::random("codex")?;
        self.starting = Some(id.clone());
        // Nothing of an earlier turn carries into this one.
        self.turn = None;
        self.asked.clear();
        self.edits.clear();
        Ok(id)
    }
    fn update(&self, update: Value) -> Out {
        Out::Update(
            json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":self.thread,"update":update}}),
        )
    }
    fn response(&mut self, v: &Value, key: &Value) -> Vec<Out> {
        // Answers to the handshake and to anything else are not ours to relay.
        if self.starting.is_none() || v["id"].as_str() != self.starting.as_deref() {
            return vec![];
        }
        self.starting = None;
        if self.thread.is_some() {
            match v["result"]["turn"]["id"].as_str() {
                Some(turn) => {
                    self.turn = Some(turn.into());
                    vec![]
                }
                None => vec![Out::Done(error(key, -32001, "guest turn failed"))],
            }
        } else {
            vec![Out::Done(match v["result"]["thread"]["id"].as_str() {
                Some(thread) => {
                    self.thread = Some(thread.into());
                    ok(key, json!({"sessionId":thread}))
                }
                None => error(key, -32001, "guest could not start a thread"),
            })]
        }
    }
    /// Whether a frame belongs to the turn the guest has accepted and not yet
    /// ended. Until it answers our start, no frame does.
    fn current(&self, p: &Value) -> bool {
        self.turn.is_some()
            && p["threadId"].as_str() == self.thread.as_deref()
            && p["turnId"].as_str() == self.turn.as_deref()
    }
    // A request from the guest. Only approvals of this turn reach the client.
    fn asks(&mut self, method: &str, v: &Value) -> Result<Out> {
        let p = &v["params"];
        let kind = match method {
            "item/commandExecution/requestApproval" => "execute",
            "item/fileChange/requestApproval" => "edit",
            _ => "",
        };
        if kind.is_empty() || !self.current(p) {
            return Ok(Out::Refuse(
                json!({"id":v["id"],"error":{"code":-32601,"message":"unsupported by this client"}}),
            ));
        }
        ensure(
            self.asked.len() < 16 && !self.asked.values().any(|k| *k == v["id"]),
            BAD,
        )?;
        let item = field(p, "itemId")?;
        let edit = self.edits.get(item);
        let paths = edit
            .and_then(|e| e["changes"].as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|c| c["path"].as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|s| !s.is_empty());
        let title = p["command"]
            .as_str()
            .or(paths.as_deref())
            .or_else(|| p["reason"].as_str())
            .unwrap_or("file change")
            .chars()
            .take(160)
            .collect::<String>();
        // What the client is asked to allow: the change itself when we have it.
        let input = edit.unwrap_or(p).clone();
        self.issued += 1;
        let key = format!("{PERMISSION}{}", self.issued);
        self.asked.insert(key.clone(), v["id"].clone());
        Ok(Out::Ask(
            key.clone(),
            json!({"jsonrpc":"2.0","id":key,"method":"session/request_permission","params":{
                "sessionId":self.thread,
                "toolCall":{"toolCallId":item,"title":title,"kind":kind,"status":"pending","rawInput":input},
                "options":[
                    {"optionId":"allow","name":"Allow","kind":"allow_once"},
                    {"optionId":"reject","name":"Reject","kind":"reject_once"}]}}),
        ))
    }
}
impl Adapter for Codex {
    fn request(&mut self, q: &Value) -> Result<Request> {
        let key = &q["id"];
        Ok(Request::Local(match q["method"].as_str() {
            Some("initialize") => ok(
                key,
                json!({"protocolVersion":1,"agentCapabilities":{"loadSession":false},"authMethods":[]}),
            ),
            Some("session/new") if self.thread.is_none() => {
                let hello = persistent::random("codex")?;
                let id = self.start()?;
                // A guest already initialized by an earlier bridge refuses the
                // first frame under its own id and still starts the thread.
                return Ok(Request::Turn(json!({"expect_id":id,"payload":[
                    {"id":hello,"method":"initialize","params":{"clientInfo":{"name":"pomar","version":env!("CARGO_PKG_VERSION")}}},
                    {"method":"initialized"},
                    {"id":id,"method":"thread/start","params":{"cwd":"/work","approvalPolicy":"untrusted"}}]})));
            }
            Some("session/new") => error(key, -32602, "one session per bridge"),
            Some("session/prompt") => {
                if self.thread.is_none()
                    || self.thread.as_deref() != q["params"]["sessionId"].as_str()
                {
                    error(key, -32602, "unknown session")
                } else if let Some(c) = content(&q["params"]["prompt"]) {
                    let id = self.start()?;
                    return Ok(Request::Turn(json!({"expect_id":id,"payload":
                        {"id":id,"method":"turn/start","params":{"threadId":self.thread,"input":c}}})));
                } else {
                    error(key, -32602, "unsupported prompt content")
                }
            }
            _ => error(key, -32601, "method not supported for this agent"),
        }))
    }
    fn inbound(&mut self, v: &Value, key: &Value) -> Result<Vec<Out>> {
        let Some(method) = v["method"].as_str() else {
            return Ok(self.response(v, key));
        };
        if v.get("id").is_some() {
            return Ok(vec![self.asks(method, v)?]);
        }
        let p = &v["params"];
        // Another thread's work, such as a subagent's, is not this session's.
        if self.thread.is_none() || p["threadId"].as_str() != self.thread.as_deref() {
            return Ok(vec![]);
        }
        let mut out = vec![];
        // Withdrawals and completions name no turn id of this shape.
        if !matches!(method, "serverRequest/resolved" | "turn/completed") && !self.current(p) {
            return Ok(out);
        }
        match method {
            "item/agentMessage/delta"
            | "item/reasoning/textDelta"
            | "item/reasoning/summaryTextDelta" => {
                let chunk = if method == "item/agentMessage/delta" {
                    "agent_message_chunk"
                } else {
                    "agent_thought_chunk"
                };
                if let Some(s) = p["delta"].as_str().filter(|s| !s.is_empty()) {
                    out.push(
                        self.update(
                            json!({"sessionUpdate":chunk,"content":{"type":"text","text":s}}),
                        ),
                    );
                }
            }
            "item/started" | "item/completed" => {
                let item = &p["item"];
                let (kind, title) = match item["type"].as_str() {
                    Some("commandExecution") => {
                        ("execute", item["command"].as_str().unwrap_or("command"))
                    }
                    Some("fileChange") => ("edit", "file change"),
                    _ => return Ok(out),
                };
                let id = field(item, "id")?;
                if kind == "edit" {
                    if method == "item/started" {
                        ensure(self.edits.len() < 16, BAD)?;
                        self.edits.insert(id.into(), item.clone());
                    } else {
                        self.edits.remove(id);
                    }
                }
                out.push(self.update(if method == "item/started" {
                    json!({"sessionUpdate":"tool_call","toolCallId":id,"title":title.chars().take(160).collect::<String>(),"kind":kind,"status":"pending","rawInput":item})
                } else {
                    let status = if item["status"] == "completed" {
                        "completed"
                    } else {
                        "failed"
                    };
                    json!({"sessionUpdate":"tool_call_update","toolCallId":id,"status":status})
                }));
            }
            "serverRequest/resolved" => {
                let gone = self.asked.iter().find(|(_, id)| **id == p["requestId"]);
                if let Some(key) = gone.map(|(key, _)| key.clone()) {
                    self.asked.remove(&key);
                    out.push(Out::Withdraw(key));
                }
            }
            "turn/completed"
                if self.turn.is_some() && p["turn"]["id"].as_str() == self.turn.as_deref() =>
            {
                self.turn = None;
                self.asked.clear();
                self.edits.clear();
                out.push(Out::Done(if p["turn"]["status"] == "completed" {
                    ok(key, json!({"stopReason":"end_turn"}))
                } else {
                    error(key, -32001, "guest turn failed")
                }));
            }
            _ => (),
        }
        Ok(out)
    }
    fn late(&self, v: &Value) -> bool {
        v["id"].as_str().is_some_and(|id| {
            !self.asked.contains_key(id)
                && id
                    .strip_prefix(PERMISSION)
                    .and_then(|n| n.parse().ok())
                    .is_some_and(|n: u64| (1..=self.issued).contains(&n))
        })
    }
    // Anything but an explicit allow declines.
    fn answer(&mut self, v: &Value) -> Result<Option<Value>> {
        if self.late(v) {
            return Ok(None);
        }
        let key = v["id"].as_str().ok_or_else(bad)?;
        let id = self.asked.remove(key).ok_or_else(bad)?;
        let o = &v["result"]["outcome"];
        let decision = if o["outcome"] == "selected" && o["optionId"] == "allow" {
            "accept"
        } else {
            "decline"
        };
        Ok(Some(json!({"id":id,"result":{"decision":decision}})))
    }
}

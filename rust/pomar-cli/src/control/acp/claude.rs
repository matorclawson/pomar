//! ACP to Claude Code stream-json, on the host. Frame shapes are those captured
//! from claude 2.1.357 in testdata/claude-2.1.357.jsonl.
//! One guest process holds one conversation, so a bridge offers one session.
use super::*;

const PERMISSION: &str = "pomar-permission-";

#[derive(Default)]
pub(super) struct Claude {
    session: Option<String>,
    // Permission requests awaiting the client: our ACP id to Claude's request
    // id and the tool input to echo back. Our ids never repeat, so any other id
    // at or below `issued` is an answer that came too late.
    asked: BTreeMap<String, (String, Value)>,
    issued: u64,
}
pub(super) enum Request {
    Local(Value),
    Turn(Value),
}
pub(super) enum Out {
    Update(Value),
    Ask(String, Value),
    Withdraw(String),
    Refuse(Value),
    Done(Value),
}
pub(super) fn ok(id: &Value, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}
fn kind(tool: &str) -> &'static str {
    match tool {
        "Read" => "read",
        "Write" | "Edit" | "NotebookEdit" => "edit",
        "Bash" => "execute",
        "Grep" | "Glob" => "search",
        "WebFetch" | "WebSearch" => "fetch",
        _ => "other",
    }
}
fn call(id: &str, tool: &str, input: &Value) -> Value {
    let detail = ["file_path", "command", "pattern", "url", "description"]
        .iter()
        .find_map(|k| input[*k].as_str());
    let title = match detail {
        Some(d) => format!("{tool}: {}", d.chars().take(160).collect::<String>()),
        None => tool.to_owned(),
    };
    json!({"toolCallId":id,"title":title,"kind":kind(tool),"status":"pending","rawInput":input})
}
pub(super) fn content(prompt: &Value) -> Option<Vec<Value>> {
    let blocks = prompt.as_array().filter(|a| !a.is_empty())?;
    blocks
        .iter()
        .map(|b| {
            let text = match b["type"].as_str()? {
                "text" => b["text"].as_str()?,
                "resource_link" => b["uri"].as_str()?,
                _ => return None,
            };
            Some(json!({"type":"text","text":text}))
        })
        .collect()
}

impl Claude {
    fn update(&self, update: Value) -> Out {
        Out::Update(
            json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":self.session,"update":update}}),
        )
    }
}
impl Adapter for Claude {
    fn request(&mut self, q: &Value) -> Result<Request> {
        let key = &q["id"];
        Ok(Request::Local(match q["method"].as_str() {
            Some("initialize") => ok(
                key,
                json!({"protocolVersion":1,"agentCapabilities":{"loadSession":false},"authMethods":[]}),
            ),
            Some("session/new") if self.session.is_none() => {
                let s = persistent::random("claude")?;
                self.session = Some(s.clone());
                ok(key, json!({"sessionId":s}))
            }
            Some("session/new") => error(key, -32602, "one session per bridge"),
            Some("session/prompt") => {
                if self.session.is_none()
                    || self.session.as_deref() != q["params"]["sessionId"].as_str()
                {
                    error(key, -32602, "unknown session")
                } else if let Some(c) = content(&q["params"]["prompt"]) {
                    return Ok(Request::Turn(json!({"until_field":"type=result",
                        "payload":{"type":"user","message":{"role":"user","content":c}}})));
                } else {
                    error(key, -32602, "unsupported prompt content")
                }
            }
            _ => error(key, -32601, "method not supported for this agent"),
        }))
    }
    // One frame from the guest during the prompt with ACP id `key`.
    fn inbound(&mut self, v: &Value, key: &Value) -> Result<Vec<Out>> {
        let mut out = vec![];
        match v["type"].as_str() {
            Some(side @ ("assistant" | "user")) => {
                for b in v["message"]["content"].as_array().into_iter().flatten() {
                    // Subagent prose is not this turn's answer; its tool calls are shown.
                    let own = side == "assistant" && v["parent_tool_use_id"].is_null();
                    match b["type"].as_str() {
                        Some(t @ ("text" | "thinking")) if own => {
                            let chunk = if t == "text" {
                                "agent_message_chunk"
                            } else {
                                "agent_thought_chunk"
                            };
                            if let Some(s) = b[t].as_str().filter(|s| !s.is_empty()) {
                                out.push(self.update(json!({"sessionUpdate":chunk,"content":{"type":"text","text":s}})));
                            }
                        }
                        Some("tool_use") => {
                            let mut u = call(field(b, "id")?, field(b, "name")?, &b["input"]);
                            u["sessionUpdate"] = json!("tool_call");
                            out.push(self.update(u));
                        }
                        Some("tool_result") => {
                            let status = if b["is_error"] == true {
                                "failed"
                            } else {
                                "completed"
                            };
                            out.push(self.update(json!({"sessionUpdate":"tool_call_update","toolCallId":field(b, "tool_use_id")?,"status":status})));
                        }
                        _ => (),
                    }
                }
            }
            Some("control_request") => {
                let id = field(v, "request_id")?;
                let r = &v["request"];
                if r["subtype"] == "can_use_tool" {
                    ensure(
                        self.asked.len() < 16 && !self.asked.values().any(|(k, _)| k == id),
                        BAD,
                    )?;
                    let tool = call(
                        field(r, "tool_use_id")?,
                        field(r, "tool_name")?,
                        &r["input"],
                    );
                    self.issued += 1;
                    let key = format!("{PERMISSION}{}", self.issued);
                    self.asked
                        .insert(key.clone(), (id.into(), r["input"].clone()));
                    out.push(Out::Ask(
                        key.clone(),
                        json!({"jsonrpc":"2.0","id":key,"method":"session/request_permission","params":{
                            "sessionId":self.session,"toolCall":tool,"options":[
                                {"optionId":"allow","name":"Allow","kind":"allow_once"},
                                {"optionId":"reject","name":"Reject","kind":"reject_once"}]}}),
                    ));
                } else {
                    out.push(Out::Refuse(json!({"type":"control_response","response":{"subtype":"error","request_id":id,"error":"unsupported by this client"}})));
                }
            }
            Some("control_cancel_request") => {
                let id = field(v, "request_id")?;
                let key = self.asked.iter().find(|(_, (k, _))| k == id);
                if let Some(key) = key.map(|(key, _)| key.clone()) {
                    self.asked.remove(&key);
                    out.push(Out::Withdraw(key));
                }
            }
            Some("result") => {
                // Unanswered requests die with their turn.
                self.asked.clear();
                // A turn limit is a failed turn here, as it is to the daemon,
                // so no caller takes its partial work for a finished one.
                let stop = match (v["subtype"].as_str(), v["stop_reason"].as_str()) {
                    _ if v["is_error"] != false => None,
                    (_, Some("max_tokens")) => Some("max_tokens"),
                    (_, Some("refusal")) => Some("refusal"),
                    _ => Some("end_turn"),
                };
                out.push(Out::Done(match stop {
                    Some(s) => ok(key, json!({"stopReason":s})),
                    None if v["subtype"] == "error_max_turns" => {
                        error(key, -32001, "guest turn limit reached")
                    }
                    None => error(key, -32001, "guest turn failed"),
                }));
            }
            _ => (),
        }
        Ok(out)
    }
    // The answer to a request of ours that is no longer open.
    fn late(&self, v: &Value) -> bool {
        v["id"].as_str().is_some_and(|id| {
            !self.asked.contains_key(id)
                && id
                    .strip_prefix(PERMISSION)
                    .and_then(|n| n.parse().ok())
                    .is_some_and(|n: u64| (1..=self.issued).contains(&n))
        })
    }
    // The client's answer to a permission request. Anything but an explicit
    // allow denies. None: the guest had already withdrawn the request.
    fn answer(&mut self, v: &Value) -> Result<Option<Value>> {
        if self.late(v) {
            return Ok(None);
        }
        let key = v["id"].as_str().ok_or_else(bad)?;
        let (id, input) = self.asked.remove(key).ok_or_else(bad)?;
        let o = &v["result"]["outcome"];
        let body = if o["outcome"] == "selected" && o["optionId"] == "allow" {
            json!({"behavior":"allow","updatedInput":input})
        } else {
            json!({"behavior":"deny","message":"denied by client"})
        };
        Ok(Some(
            json!({"type":"control_response","response":{"subtype":"success","request_id":id,"response":body}}),
        ))
    }
}

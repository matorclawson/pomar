//! ACP to Claude Code stream-json, on the host. Frame shapes are those captured
//! from claude 2.1.357 in testdata/claude-2.1.357.jsonl.
//! One guest process holds one conversation, so a bridge offers one session.
use super::*;

#[derive(Default)]
pub(super) struct Claude {
    session: Option<String>,
    // Permission requests awaiting the client, with the tool input to echo back.
    asked: BTreeMap<String, Value>,
    // Requests no longer open, whose late answers are ignored. Oldest first.
    withdrawn: Vec<String>,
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
fn ok(id: &Value, result: Value) -> Value {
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
fn content(prompt: &Value) -> Option<Vec<Value>> {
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
    pub(super) fn request(&mut self, q: &Value) -> Result<Request> {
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
                    return Ok(Request::Turn(
                        json!({"type":"user","message":{"role":"user","content":c}}),
                    ));
                } else {
                    error(key, -32602, "unsupported prompt content")
                }
            }
            _ => error(key, -32601, "method not supported for this agent"),
        }))
    }
    fn update(&self, update: Value) -> Out {
        Out::Update(
            json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":self.session,"update":update}}),
        )
    }
    // One frame from the guest during the prompt with ACP id `key`.
    pub(super) fn inbound(&mut self, v: &Value, key: &Value) -> Result<Vec<Out>> {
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
                    ensure(self.asked.len() < 16 && !self.asked.contains_key(id), BAD)?;
                    let tool = call(
                        field(r, "tool_use_id")?,
                        field(r, "tool_name")?,
                        &r["input"],
                    );
                    self.asked.insert(id.into(), r["input"].clone());
                    out.push(Out::Ask(
                        id.into(),
                        json!({"jsonrpc":"2.0","id":id,"method":"session/request_permission","params":{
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
                if self.asked.remove(id).is_some() {
                    self.retire(id.into());
                    out.push(Out::Withdraw(id.into()));
                }
            }
            Some("result") => {
                for id in std::mem::take(&mut self.asked).into_keys() {
                    self.retire(id);
                }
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
    fn retire(&mut self, id: String) {
        if self.withdrawn.len() >= 64 {
            self.withdrawn.remove(0);
        }
        self.withdrawn.push(id);
    }
    // True once for the late answer to a retired request.
    pub(super) fn late(&mut self, v: &Value) -> bool {
        let at = self.withdrawn.iter().position(|id| v["id"] == id.as_str());
        at.map(|i| self.withdrawn.remove(i)).is_some()
    }
    // The client's answer to a permission request. Anything but an explicit
    // allow denies. None: the guest had already withdrawn the request.
    pub(super) fn answer(&mut self, v: &Value) -> Result<Option<Value>> {
        let id = v["id"].as_str().ok_or_else(bad)?;
        if self.late(v) {
            return Ok(None);
        }
        let input = self.asked.remove(id).ok_or_else(bad)?;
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

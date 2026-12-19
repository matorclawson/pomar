//! The JSON a client sends to create a session, send to one and stop one,
//! written byte for byte as the reference's `encoding/json` writes the
//! request types: members in declaration order, the ones the type marks
//! `omitempty` left out when empty or zero, and `<`, `>`, `&`, U+2028 and
//! U+2029 escaped. The behaviour is stated by
//! `contracts/v1/session/requests.json`.

use crate::meta::Object;

/// `POST /v1/sessions`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CreateRequest {
    pub operation: String,
    pub name: String,
    pub kind: String,
    pub path: String,
    /// `None` is written as `null`, `Some` of nothing as `[]`.
    pub args: Option<Vec<String>>,
    /// `None` is written as `null`, `Some` of nothing as `[]`.
    pub env: Option<Vec<String>>,
    pub dir: String,
    pub cols: u16,
    pub rows: u16,
    pub state_channel: bool,
    pub expected_sha256: String,
    pub preserves_install_path: bool,
}

/// `POST /v1/sessions/{name}/send`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SendRequest {
    pub operation: String,
    pub text: String,
    pub take: bool,
    pub session: String,
    /// `Some(0)` is an epoch, and is written.
    pub epoch: Option<u64>,
    pub when_ready: bool,
    pub ready_wait_ms: i64,
    pub accept_wait_ms: i64,
    pub paste: bool,
    pub raw: bool,
    pub ack_unknown: bool,
}

/// `POST /v1/sessions/{name}/stop`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct StopRequest {
    pub operation: String,
}

fn finish(mut object: Object) -> String {
    object.0.push('}');
    object.0
}

impl CreateRequest {
    pub fn to_json(&self) -> String {
        let mut o = Object(String::from("{"));
        o.text("operation", &self.operation);
        o.text("name", &self.name);
        o.text("kind", &self.kind);
        o.text("path", &self.path);
        o.list("args", self.args.as_deref());
        o.list("env", self.env.as_deref());
        o.text("dir", &self.dir);
        o.number("cols", u64::from(self.cols));
        o.number("rows", u64::from(self.rows));
        if self.state_channel {
            o.flag("state_channel", true);
        }
        o.optional_text("expected_sha256", &self.expected_sha256);
        if self.preserves_install_path {
            o.flag("preserves_install_path", true);
        }
        finish(o)
    }
}

impl SendRequest {
    pub fn to_json(&self) -> String {
        let mut o = Object(String::from("{"));
        o.text("operation", &self.operation);
        o.text("text", &self.text);
        o.flag("take", self.take);
        o.optional_text("session", &self.session);
        if let Some(epoch) = self.epoch {
            o.number("epoch", epoch);
        }
        if self.when_ready {
            o.flag("when_ready", true);
        }
        if self.ready_wait_ms != 0 {
            o.signed("ready_wait_ms", self.ready_wait_ms);
        }
        if self.accept_wait_ms != 0 {
            o.signed("accept_wait_ms", self.accept_wait_ms);
        }
        if self.paste {
            o.flag("paste", true);
        }
        if self.raw {
            o.flag("raw", true);
        }
        if self.ack_unknown {
            o.flag("ack_unknown", true);
        }
        finish(o)
    }
}

impl StopRequest {
    pub fn to_json(&self) -> String {
        let mut o = Object(String::from("{"));
        o.text("operation", &self.operation);
        finish(o)
    }
}

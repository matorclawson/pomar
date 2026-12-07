//! The version 2 meta messages, written byte for byte as the reference writes
//! them: members in declaration order, the optional ones left out when empty
//! or zero, and `<`, `>`, `&`, U+2028 and U+2029 escaped.

use std::fmt::Write as _;
use std::io::Write;

use crate::{write_frame, FrameError, CONTROL, MAX_META, PRESENCE, STATE};

/// A control frame's payload.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ControlMsg {
    pub op: String,
    pub event: String,
    pub epoch: u64,
    pub reason: String,
}

/// A presence frame's payload.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PresenceMsg {
    pub session: String,
    /// `None` is written as `null`, `Some` of nothing as `[]`.
    pub viewers: Option<Vec<String>>,
    pub controller: String,
    pub epoch: u64,
    pub you: String,
}

/// A state frame's payload.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentState {
    pub state: String,
    pub detail: String,
    pub seen: String,
    pub seq: u64,
    pub state_seq: u64,
    pub accepted_input: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Message {
    Control(ControlMsg),
    Presence(PresenceMsg),
    State(AgentState),
}

/// Writes a meta frame carrying `message`, or nothing if its JSON is over
/// the bound.
pub fn write_meta(output: &mut (impl Write + ?Sized), message: &Message) -> Result<(), FrameError> {
    let mut object = Object(String::from("{"));
    let kind = match message {
        Message::Control(m) => {
            object.optional_text("op", &m.op);
            object.optional_text("event", &m.event);
            if m.epoch != 0 {
                object.number("epoch", m.epoch);
            }
            object.optional_text("reason", &m.reason);
            CONTROL
        }
        Message::Presence(m) => {
            object.text("session", &m.session);
            object.list("viewers", m.viewers.as_deref());
            object.optional_text("controller", &m.controller);
            object.number("epoch", m.epoch);
            object.text("you", &m.you);
            PRESENCE
        }
        Message::State(m) => {
            object.text("state", &m.state);
            object.optional_text("detail", &m.detail);
            object.optional_text("seen", &m.seen);
            object.number("seq", m.seq);
            object.number("state_seq", m.state_seq);
            object.optional_text("accepted_input", &m.accepted_input);
            STATE
        }
    };
    object.0.push('}');
    if object.0.len() > MAX_META {
        return Err(FrameError::TooLarge);
    }
    write_frame(output, kind, object.0.as_bytes())
}

pub(crate) struct Object(pub(crate) String);

impl Object {
    /// Member names are this module's own and need no escaping.
    pub(crate) fn name(&mut self, name: &str) {
        if self.0.len() > 1 {
            self.0.push(',');
        }
        self.0.push('"');
        self.0.push_str(name);
        self.0.push_str("\":");
    }

    pub(crate) fn text(&mut self, name: &str, value: &str) {
        self.name(name);
        quote(&mut self.0, value);
    }

    pub(crate) fn optional_text(&mut self, name: &str, value: &str) {
        if !value.is_empty() {
            self.text(name, value);
        }
    }

    pub(crate) fn signed(&mut self, name: &str, value: i64) {
        self.name(name);
        self.0.push_str(&value.to_string());
    }

    pub(crate) fn flag(&mut self, name: &str, value: bool) {
        self.name(name);
        self.0.push_str(if value { "true" } else { "false" });
    }

    pub(crate) fn number(&mut self, name: &str, value: u64) {
        self.name(name);
        self.0.push_str(&value.to_string());
    }

    pub(crate) fn list(&mut self, name: &str, values: Option<&[String]>) {
        self.name(name);
        let Some(values) = values else {
            self.0.push_str("null");
            return;
        };
        self.0.push('[');
        for (index, value) in values.iter().enumerate() {
            if index > 0 {
                self.0.push(',');
            }
            quote(&mut self.0, value);
        }
        self.0.push(']');
    }
}

pub(crate) fn quote(out: &mut String, value: &str) {
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0'..='\u{1f}' | '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => {
                // Writing to a String cannot fail.
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            _ => out.push(c),
        }
    }
    out.push('"');
}

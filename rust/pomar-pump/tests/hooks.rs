//! The pump's meta hooks get a message only if it read without a bad member.

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use pomar_frame::{write_frame, CLOSE, CONTROL, NOTICE, PRESENCE, STATE};
use pomar_pump::{pump, Hooks, Stream};

/// A service that has said all it will say.
struct Script(Mutex<VecDeque<u8>>);

impl Stream for Script {
    fn read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let count = buffer.len().min(bytes.len());
        for slot in &mut buffer[..count] {
            *slot = bytes.pop_front().expect("a byte");
        }
        Ok(count)
    }
    fn write(&self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }
    fn close(&self) {}
}

#[test]
fn a_message_with_a_bad_member_is_not_handed_over() {
    let mut service = Vec::new();
    for (kind, payload) in [
        (NOTICE, &b"you fell behind"[..]),
        (
            PRESENCE,
            br#"{"session":"s","viewers":["uid:1"],"epoch":2,"you":"viewer"}"#,
        ),
        (PRESENCE, br#"{"session":"s","epoch":"2"}"#),
        (STATE, br#"{"state":"idle","seq":3,"state_seq":2}"#),
        (STATE, br#"{"state":"idle","seq":-1}"#),
        (CONTROL, br#"{"EVENT":"granted","epoch":4}"#),
        (CONTROL, br#"{"epoch":1.5}"#),
    ] {
        write_frame(&mut service, kind, payload).expect("a frame");
    }
    write_frame(&mut service, CLOSE, &[]).expect("a frame");
    let stream = Arc::new(Script(Mutex::new(service.into())));
    let (mut notices, mut presences, mut states, mut controls) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let hooks = Hooks {
        notice: Some(Box::new(|text| notices.push(text.to_vec()))),
        presence: Some(Box::new(|m| presences.push(m))),
        state: Some(Box::new(|m| states.push(m))),
        control: Some(Box::new(|m| controls.push(m))),
        ..Hooks::default()
    };
    let detached = pump(stream, io::empty(), &mut Vec::new(), 80, 24, None, hooks).expect("a pump");
    assert!(!detached);
    assert_eq!(notices, [b"you fell behind".to_vec()]);
    assert_eq!(presences.len(), 1);
    assert_eq!(presences[0].epoch, 2);
    assert_eq!(
        presences[0].viewers.as_deref(),
        Some(&["uid:1".to_owned()][..])
    );
    assert_eq!(states.len(), 1);
    assert_eq!((states[0].seq, states[0].state_seq), (3, 2));
    assert_eq!(controls.len(), 1);
    assert_eq!(
        (controls[0].event.as_str(), controls[0].epoch),
        ("granted", 4)
    );
}

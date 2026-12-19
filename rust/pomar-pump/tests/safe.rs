//! The pump's `safe` hook: after each write to the screen, whether the output
//! stands between sequences and characters.

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use pomar_frame::{write_frame, CLOSE, DATA};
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

/// The screen, which the hook can read back.
#[derive(Clone, Default)]
struct Screen(Arc<Mutex<Vec<u8>>>);

impl io::Write for Screen {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn safe_follows_the_outputs_parser_state() {
    let mut service = Vec::new();
    for chunk in [&b"ab"[..], b"\x1b[3", b"1m", b"\xe2\x82", b"\xac"] {
        write_frame(&mut service, DATA, chunk).expect("a frame");
    }
    write_frame(&mut service, CLOSE, &[]).expect("a frame");
    let stream = Arc::new(Script(Mutex::new(service.into())));
    let mut screen = Screen::default();
    let seen_screen = screen.clone();
    let mut seen = Vec::new();
    let hooks = Hooks {
        // called after the write, so the screen already holds the chunk
        safe: Some(Box::new(|safe| {
            let written = seen_screen.0.lock().unwrap_or_else(PoisonError::into_inner);
            seen.push((written.len(), safe));
        })),
        ..Hooks::default()
    };
    let detached = pump(stream, io::empty(), &mut screen, 80, 24, None, hooks).expect("a pump");
    assert!(!detached);
    let written = screen.0.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(*written, b"ab\x1b[31m\xe2\x82\xac");
    assert_eq!(
        seen,
        [(2, true), (5, false), (7, true), (9, false), (10, true)]
    );
}

//! The attach client's pump, corresponding to `Pump` and `PumpWith` in
//! internal/sessiond/client.go: a local terminal carried over an attach
//! stream until the session ends, the stream drops, or the detach key is
//! typed. The detach behaviour is stated by
//! `contracts/v1/terminal/detach.json`.
//!
//! Everything of the reference's pump is ported. As there, the presence, state
//! and control hooks are called only with a message that read without a bad
//! member; a frame with one is dropped.

use std::fmt;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use pomar_termstate::Model;

use pomar_frame::{
    read_control, read_frame, read_presence, read_state, resize_payload, write_frame, write_meta,
    AgentState, ControlMsg, FrameError, Message, PresenceMsg, Version, CLOSE, CONTROL, DATA,
    MAX_COLS, MAX_ROWS, NOTICE, PRESENCE, RESIZE, STATE,
};

/// Typing this byte detaches. It is never sent.
pub const DETACH_KEY: u8 = 0x1d;

/// Bounds sending, after the detach key, what was typed before it and the
/// close frame, counted from the key.
pub const DETACH_TIMEOUT: Duration = Duration::from_secs(5);

/// An attach stream. Reads, writes and closes come from different threads,
/// and closing must wake a read or write that is stuck on it, as closing a
/// socket does.
pub trait Stream: Send + Sync {
    fn read(&self, buffer: &mut [u8]) -> io::Result<usize>;
    /// Each call takes all of `bytes` or fails: a call that takes less
    /// refuses the frame (see `pomar_frame::write_frame`).
    fn write(&self, bytes: &[u8]) -> io::Result<usize>;
    fn close(&self);
}

struct Wire<'a>(&'a dyn Stream);

impl Read for Wire<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer)
    }
}

impl Write for Wire<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

type Notice<'a> = Box<dyn FnMut(&[u8]) + 'a>;
/// What a pump hands its caller beside the screen. Each is called, on the
/// pumping thread, as its frame comes. Any may be absent.
#[derive(Default)]
pub struct Hooks<'a> {
    /// A notice's text.
    pub notice: Option<Notice<'a>>,
    /// The session's presence.
    pub presence: Option<Box<dyn FnMut(PresenceMsg) + 'a>>,
    /// The agent state its adapter last reported.
    pub state: Option<Box<dyn FnMut(AgentState) + 'a>>,
    /// A control answer or change.
    pub control: Option<Box<dyn FnMut(ControlMsg) + 'a>>,
    /// The caller's control requests (`op` request, take or release), sent to
    /// the session.
    pub requests: Option<Receiver<ControlMsg>>,
    /// Called after each write to the screen, with whether the screen now
    /// stands between sequences and characters, where the caller may write
    /// its own (a window title) without splitting the program's.
    pub safe: Option<Box<dyn FnMut(bool) + 'a>>,
    /// Replaces [`DETACH_TIMEOUT`] in a test.
    #[doc(hidden)]
    pub detach_wait: Option<Duration>,
}

#[derive(Debug)]
pub enum PumpError {
    Frame(FrameError),
    Io(io::Error),
}

impl fmt::Display for PumpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Frame(error) => error.fmt(f),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for PumpError {}

impl From<FrameError> for PumpError {
    fn from(error: FrameError) -> Self {
        Self::Frame(error)
    }
}

impl From<io::Error> for PumpError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Default)]
struct Phase {
    /// The writes of the detach are over.
    detached: bool,
    /// They outlasted their bound.
    expired: bool,
    /// The bound is no longer needed.
    cancelled: bool,
}

struct Shared {
    stream: Arc<dyn Stream>,
    /// One frame is written at a time.
    writing: Mutex<()>,
    /// Set before anything of the detach is written, because the service may
    /// hang up as soon as it has the close frame, before that write returns.
    detaching: AtomicBool,
    phase: Mutex<Phase>,
    changed: Condvar,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn send(&self, kind: u8, payload: &[u8]) -> Result<(), FrameError> {
        let _writing = lock(&self.writing);
        write_frame(&mut Wire(&*self.stream), kind, payload)
    }

    fn send_request(&self, request: ControlMsg) -> Result<(), FrameError> {
        let message = Message::Control(ControlMsg {
            op: request.op,
            ..ControlMsg::default()
        });
        let _writing = lock(&self.writing);
        write_meta(&mut Wire(&*self.stream), &message)
    }

    fn set(&self, change: impl FnOnce(&mut Phase)) {
        change(&mut lock(&self.phase));
        self.changed.notify_all();
    }

    fn over(&self) -> bool {
        let phase = lock(&self.phase);
        phase.detached || phase.expired
    }

    fn wait_over(&self) {
        let phase = lock(&self.phase);
        drop(
            self.changed
                .wait_while(phase, |p| !(p.detached || p.expired))
                .unwrap_or_else(PoisonError::into_inner),
        );
    }

    /// A service that stops reading can't hold the caller: at the deadline,
    /// counted from the key, the stream is closed under the writes and the
    /// read. The deadline is fixed by the caller, so a late start of this
    /// thread shortens its wait instead of extending the bound.
    fn expire_at(&self, deadline: Instant) {
        let phase = lock(&self.phase);
        let (mut phase, timeout) = self
            .changed
            .wait_timeout_while(
                phase,
                deadline.saturating_duration_since(Instant::now()),
                |p| !p.cancelled,
            )
            .unwrap_or_else(PoisonError::into_inner);
        if timeout.timed_out() {
            phase.expired = true;
            drop(phase);
            self.changed.notify_all();
            self.stream.close();
        }
    }
}

fn read_input(shared: &Shared, input: &mut dyn Read, wait: Duration) {
    let mut buffer = [0; 4096];
    loop {
        let (count, ended) = match input.read(&mut buffer) {
            Ok(count) => (count, count == 0),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => (0, true),
        };
        if let Some(key) = buffer[..count].iter().position(|&b| b == DETACH_KEY) {
            shared.detaching.store(true, Ordering::SeqCst);
            let deadline = Instant::now() + wait;
            thread::scope(|scope| {
                scope.spawn(|| shared.expire_at(deadline));
                if key > 0 {
                    let _ = shared.send(DATA, &buffer[..key]);
                }
                let _ = shared.send(CLOSE, &[]);
                shared.set(|p| p.detached = true);
                shared.stream.close();
                shared.set(|p| p.cancelled = true);
            });
            return;
        }
        if count > 0 && shared.send(DATA, &buffer[..count]).is_err() {
            return;
        }
        if ended {
            let _ = shared.send(CLOSE, &[]);
            return;
        }
    }
}

/// Carries a local terminal over `stream`: the window size first, then input,
/// each size change, and the session's screen to `out`, until the session
/// ends, the stream drops, or the detach key is typed. The detach key is
/// never sent. Returns whether the client detached by its key.
///
/// `input` is read on a thread of its own that outlives the call if nothing
/// more is typed, as the reference's does.
pub fn pump(
    stream: Arc<dyn Stream>,
    input: impl Read + Send + 'static,
    out: &mut impl Write,
    cols: u16,
    rows: u16,
    resizes: Option<Receiver<(u16, u16)>>,
    mut hooks: Hooks<'_>,
) -> Result<bool, PumpError> {
    pump_inner(stream, input, out, Some((cols, rows)), resizes, &mut hooks)
}

/// Read-only observers may detach locally but never send keys or window sizes.
pub fn view(
    stream: Arc<dyn Stream>,
    input: impl Read + Send + 'static,
    out: &mut impl Write,
) -> Result<bool, PumpError> {
    struct DetachOnly<T>(T);
    impl<T: Read> Read for DetachOnly<T> {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            if b.is_empty() {
                return Ok(0);
            }
            loop {
                let n = self.0.read(b)?;
                if n == 0 {
                    return Ok(0);
                }
                if b[..n].contains(&DETACH_KEY) {
                    b[0] = DETACH_KEY;
                    return Ok(1);
                }
            }
        }
    }
    pump_inner(
        stream,
        DetachOnly(input),
        out,
        None,
        None,
        &mut Hooks::default(),
    )
}
fn pump_inner(
    stream: Arc<dyn Stream>,
    input: impl Read + Send + 'static,
    out: &mut impl Write,
    size: Option<(u16, u16)>,
    resizes: Option<Receiver<(u16, u16)>>,
    hooks: &mut Hooks<'_>,
) -> Result<bool, PumpError> {
    let shared = Arc::new(Shared {
        stream,
        writing: Mutex::new(()),
        detaching: AtomicBool::new(false),
        phase: Mutex::new(Phase::default()),
        changed: Condvar::new(),
    });
    if let Some((cols, rows)) = size {
        shared.send(RESIZE, &resize_payload(cols, rows))?;
    }
    let wait = hooks.detach_wait.unwrap_or(DETACH_TIMEOUT);
    let stop = Arc::new(AtomicBool::new(false));
    {
        let shared = Arc::clone(&shared);
        let mut input = input;
        thread::spawn(move || read_input(&shared, &mut input, wait));
    }
    if let Some(resizes) = resizes {
        let shared = Arc::clone(&shared);
        thread::spawn(move || {
            for (cols, rows) in resizes {
                if (1..=MAX_COLS).contains(&cols)
                    && (1..=MAX_ROWS).contains(&rows)
                    && shared.send(RESIZE, &resize_payload(cols, rows)).is_err()
                {
                    return;
                }
            }
        });
    }
    if let Some(requests) = hooks.requests.take() {
        let shared = Arc::clone(&shared);
        let stop = Arc::clone(&stop);
        thread::spawn(move || loop {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            match requests.recv_timeout(Duration::from_millis(20)) {
                Ok(request) => {
                    if shared.send_request(request).is_err() {
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(_) => return,
            }
        });
    }
    let result = relay(&shared, out, hooks);
    stop.store(true, Ordering::SeqCst);
    result
}

fn relay(shared: &Shared, out: &mut impl Write, hooks: &mut Hooks<'_>) -> Result<bool, PumpError> {
    // follows the output's parser state, for `safe`
    let mut model = hooks.safe.is_some().then(Model::new);
    loop {
        let got = read_frame(&mut Wire(&*shared.stream), Version::V2);
        if shared.detaching.load(Ordering::SeqCst) {
            // Whatever was read, or failed to be, the person detached. Let what
            // they typed before the key, and the close, go out, within the
            // bound even if closing the stream doesn't free a stuck write.
            match got {
                Ok(frame) if frame.kind != CLOSE => {
                    if !shared.over() {
                        continue; // keep draining, so the service can keep reading
                    }
                }
                _ => shared.wait_over(),
            }
            return Ok(true);
        }
        let frame = match got {
            Err(FrameError::End) => return Ok(false),
            Err(error) => return Err(error.into()),
            Ok(frame) if frame.kind == CLOSE => return Ok(false),
            Ok(frame) => frame,
        };
        match frame.kind {
            DATA => {
                out.write_all(&frame.payload)?;
                out.flush()?;
                if let (Some(model), Some(safe)) = (&mut model, &mut hooks.safe) {
                    model.feed(&frame.payload);
                    safe(model.between_sequences());
                }
            }
            NOTICE => call(&mut hooks.notice, &frame.payload),
            PRESENCE => {
                if let Some(hook) = &mut hooks.presence {
                    let read = read_presence(&frame.payload);
                    if !read.bad_field {
                        hook(read.message);
                    }
                }
            }
            STATE => {
                if let Some(hook) = &mut hooks.state {
                    let read = read_state(&frame.payload);
                    if !read.bad_field {
                        hook(read.message);
                    }
                }
            }
            CONTROL => {
                if let Some(hook) = &mut hooks.control {
                    let read = read_control(&frame.payload);
                    if !read.bad_field {
                        hook(read.message);
                    }
                }
            }
            _ => {}
        }
    }
}

fn call(hook: &mut Option<Notice<'_>>, payload: &[u8]) {
    if let Some(hook) = hook {
        hook(payload);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Closing(AtomicBool);

    impl Stream for Closing {
        fn read(&self, _: &mut [u8]) -> io::Result<usize> {
            Ok(0)
        }
        fn write(&self, bytes: &[u8]) -> io::Result<usize> {
            Ok(bytes.len())
        }
        fn close(&self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    fn shared() -> Arc<Shared> {
        Arc::new(Shared {
            stream: Arc::new(Closing(AtomicBool::new(false))),
            writing: Mutex::new(()),
            detaching: AtomicBool::new(false),
            phase: Mutex::new(Phase::default()),
            changed: Condvar::new(),
        })
    }

    #[test]
    fn a_deadline_already_past_expires_at_once() {
        let shared = shared();
        let started = Instant::now();
        // the bound's thread starts a minute after the key it counts from
        shared.expire_at(started - Duration::from_secs(60));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(shared.over());
    }

    #[test]
    fn a_cancelled_bound_does_not_expire() {
        let shared = shared();
        shared.set(|p| p.cancelled = true);
        shared.expire_at(Instant::now() + Duration::from_secs(60));
        assert!(!shared.over());
    }
}

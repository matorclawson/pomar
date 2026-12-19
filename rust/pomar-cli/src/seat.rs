//! Experimental one-shot attach on a trusted guest relay.
use pomar_frame::*;
use std::{
    io::{self, IsTerminal, Read, Write},
    os::unix::net::UnixStream,
    sync::Arc,
    time::{Duration, Instant},
};
struct Wire(UnixStream);
impl pomar_pump::Stream for Wire {
    fn read(&self, b: &mut [u8]) -> io::Result<usize> {
        (&self.0).read(b)
    }
    fn write(&self, b: &[u8]) -> io::Result<usize> {
        (&self.0).write_all(b)?;
        Ok(b.len())
    }
    fn close(&self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}
struct Restore(libc::termios);
impl Drop for Restore {
    fn drop(&mut self) {
        // The PTY master may wait for our exit before reading the reset.
        // Restore immediately without waiting on that reader or flushing queues.
        // SAFETY: stdin is still live and the saved termios came from tcgetattr.
        while unsafe { libc::tcsetattr(0, libc::TCSANOW, &self.0) } < 0 {
            if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                break;
            }
        }
    }
}
fn terminal() -> io::Result<(Option<Restore>, u16, u16)> {
    if !io::stdin().is_terminal() {
        return Ok((None, 80, 24));
    }
    // SAFETY: stdin remains live and the saved settings are restored on return.
    unsafe {
        let mut saved = std::mem::zeroed();
        if libc::tcgetattr(0, &mut saved) < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut raw = saved;
        libc::cfmakeraw(&mut raw);
        if libc::tcsetattr(0, libc::TCSANOW, &raw) < 0 {
            return Err(io::Error::last_os_error());
        }
        let (cols, rows) = dimensions().unwrap_or((80, 24));
        Ok((Some(Restore(saved)), cols, rows))
    }
}
pub(crate) fn dimensions() -> Option<(u16, u16)> {
    // SAFETY: ioctl fills one initialized winsize for stdin.
    unsafe {
        let mut ws: libc::winsize = std::mem::zeroed();
        if libc::ioctl(0, libc::TIOCGWINSZ, &mut ws) < 0 {
            return None;
        }
        match (ws.ws_col, ws.ws_row) {
            (c @ 1..=MAX_COLS, r @ 1..=MAX_ROWS) if u32::from(c) * u32::from(r) <= 16384 => {
                Some((c, r))
            }
            _ => None,
        }
    }
}
// The CLI is single-threaded at installation. A caught disposition allows
// Darwin to queue WINCH even when the inherited disposition was ignore.
extern "C" fn winch_noop(_: libc::c_int) {}
struct Winch {
    old: libc::sigaction,
    mask: libc::sigset_t,
    set: libc::sigset_t,
    worker: Option<std::thread::JoinHandle<()>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
}
impl Winch {
    fn install() -> io::Result<Self> {
        // SAFETY: all action and set storage lives across the libc calls.
        unsafe {
            let mut old = std::mem::zeroed();
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = winch_noop as *const () as usize;
            libc::sigemptyset(&mut action.sa_mask);
            let mut set = std::mem::zeroed();
            let mut mask = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGWINCH);
            if libc::sigaction(libc::SIGWINCH, &action, &mut old) != 0 {
                return Err(io::Error::last_os_error());
            }
            let rc = libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut mask);
            if rc != 0 {
                libc::sigaction(libc::SIGWINCH, &old, std::ptr::null_mut());
                return Err(io::Error::from_raw_os_error(rc));
            }
            Ok(Self {
                old,
                mask,
                set,
                worker: None,
                stop: Arc::default(),
            })
        }
    }
    fn watch(
        &mut self,
        mut last: (u16, u16),
        history: Option<std::path::PathBuf>,
    ) -> io::Result<std::sync::mpsc::Receiver<(u16, u16)>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let set = self.set;
        let stop = self.stop.clone();
        self.worker = Some(
            std::thread::Builder::new()
                .name("terminal-size".into())
                .spawn(move || {
                    loop {
                        let mut signal = 0;
                        // SAFETY: WINCH was blocked before creating the thread.
                        let rc = unsafe { libc::sigwait(&set, &mut signal) };
                        if stop.load(std::sync::atomic::Ordering::Acquire) {
                            break;
                        }
                        if rc == libc::EINTR {
                            continue;
                        }
                        if rc != 0 {
                            break;
                        }
                        if let Some(size) = dimensions() {
                            if size != last {
                                mirror_size(history.as_deref(), size);
                            }
                            if size != last && tx.send(size).is_err() {
                                break;
                            }
                            last = size;
                        }
                    }
                })?,
        );
        Ok(rx)
    }
}
impl Drop for Winch {
    fn drop(&mut self) {
        use std::os::unix::thread::JoinHandleExt;
        if let Some(worker) = self.worker.take() {
            self.stop.store(true, std::sync::atomic::Ordering::Release);
            // SAFETY: worker is joinable and its pthread ID still belongs to it.
            unsafe {
                libc::pthread_kill(worker.as_pthread_t() as _, libc::SIGWINCH);
            }
            let _ = worker.join();
        }
        // SAFETY: restore the actual inherited state on the installing thread.
        unsafe {
            libc::sigaction(libc::SIGWINCH, &self.old, std::ptr::null_mut());
            libc::pthread_sigmask(libc::SIG_SETMASK, &self.mask, std::ptr::null_mut());
        }
    }
}
// The title stack belongs to this interactive viewer only. Reassert the
// title after the initial snapshot and on discarded input, never in receipts.
const VIEW_TITLE: &[u8] = b"\x1b]2;Pomar [VIEW-ONLY | Ctrl-] to detach]\x1b\\";
struct ViewInput<R, W> {
    input: R,
    notice: W,
    last: Option<Instant>,
    enabled: bool,
}
impl<R: Read, W: Write> Read for ViewInput<R, W> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.input.read(buf)?;
        if self.enabled
            && n > 0
            && !buf[..n].contains(&pomar_pump::DETACH_KEY)
            && self
                .last
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(2))
        {
            self.last = Some(Instant::now());
            let _ = self.notice.write_all(VIEW_TITLE);
            let _ = self.notice.write_all(b"\x07");
            let _ = self.notice.flush();
        }
        // pomar_pump::view consumes the buffer locally and only accepts Ctrl-].
        Ok(n)
    }
}
pub fn attach(wire: UnixStream, seat: Seat, view: bool, out: &mut impl Write) -> io::Result<bool> {
    attach_sized(wire, seat, view, out, None)
}
// v2 does not broadcast controller geometry to viewers. Mirror our own
// resize notifications locally without injecting bytes into the guest.
fn mirror_size(history: Option<&std::path::Path>, (cols, rows): (u16, u16)) {
    if let Some(path) = history {
        if let Ok(mut w) = pomar_local::dial(path, pomar_local::effective_uid()) {
            let _ = w.write_all(&resize_payload(cols, rows));
        }
    }
}
pub fn attach_sized(
    wire: UnixStream,
    seat: Seat,
    view: bool,
    out: &mut impl Write,
    history: Option<std::path::PathBuf>,
) -> io::Result<bool> {
    let mut winch = (!view && io::stdin().is_terminal())
        .then(Winch::install)
        .transpose()?;
    let interactive =
        io::stderr().is_terminal() && io::stdin().is_terminal() && io::stdout().is_terminal();
    if interactive {
        let (c, r) = dimensions().unwrap_or((80, 24));
        eprintln!(
            "Pomar • {} • {} • local {c}×{r} • Ctrl-] detaches",
            seat.session(),
            if view {
                "VIEW-ONLY"
            } else {
                "requesting control"
            }
        );
    }
    let (_restore, cols, rows) = terminal()?;

    let title = interactive && view;
    if title {
        let _ = io::stderr().write_all(b"\x1b[22;2t");
    }
    let mut displayed = false;
    let result = (|| -> io::Result<bool> {
        let mut handshake = Handshake {
            socket: &wire,
            deadline: Instant::now() + Duration::from_secs(5),
        };
        handshake.write_all(seat.preface())?;
        negotiate(&mut handshake, &seat, view, out, &mut displayed)?;
        displayed = true;
        wire.set_read_timeout(None)?;
        wire.set_write_timeout(None)?;
        let wire = Arc::new(Wire(wire));
        if view {
            if title {
                let _ = io::stderr().write_all(VIEW_TITLE);
            }
            pomar_pump::view(
                wire,
                ViewInput {
                    input: io::stdin(),
                    notice: io::stderr(),
                    last: None,
                    enabled: title,
                },
                out,
            )
        } else {
            let (cols, rows) = dimensions().unwrap_or((cols, rows));
            mirror_size(history.as_deref(), (cols, rows));
            let sizes = winch
                .as_mut()
                .map(|guard| guard.watch((cols, rows), history))
                .transpose()?;
            pomar_pump::pump(
                wire,
                io::stdin(),
                out,
                cols,
                rows,
                sizes,
                Default::default(),
            )
        }
        .map_err(io::Error::other)
    })();
    if (displayed || title) && io::stdout().is_terminal() {
        reset_display(out, title)
    }
    result
}

fn reset_display(out: &mut impl Write, title: bool) {
    // Cancel an unfinished sequence before leaving a guest TUI. Reset both
    // screens' common modes while the local terminal is still raw.
    // Clear the restored primary screen before printing the next host prompt.
    let _=out.write_all(b"\x18\x1b[?2026l\x1b[?1049l\x1b[?1047l\x1b[?47l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1004l\x1b[?1006l\x1b[?2004l\x1b[?25h\x1b[0m\x1b[2J\x1b[H");
    let _ = out.flush();
    if title {
        let _ = io::stderr().write_all(b"\x1b[23;2t");
    }
}

// One deadline covers the preface, every fragment and the optional retry.
// Socket timeouts alone reset on progress, so recompute before each syscall.
struct Handshake<'a> {
    socket: &'a UnixStream,
    deadline: Instant,
}
impl Handshake<'_> {
    fn remaining(&self) -> io::Result<Duration> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "seat handshake timed out",
            ));
        }
        Ok(left)
    }
    fn take(&mut self, epoch: u64) -> io::Result<()> {
        let mut frame = vec![];
        write_meta(
            &mut frame,
            &Message::Control(ControlMsg {
                op: "take".into(),
                epoch,
                ..Default::default()
            }),
        )
        .map_err(io::Error::other)?;
        self.write_all(&frame)
    }
}
impl Read for Handshake<'_> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.socket.set_read_timeout(Some(self.remaining()?))?;
        self.socket.read(b)
    }
}
impl Write for Handshake<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.socket.set_write_timeout(Some(self.remaining()?))?;
        self.socket.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn negotiate(
    wire: &mut Handshake<'_>,
    seat: &Seat,
    view: bool,
    out: &mut impl Write,
    displayed: &mut bool,
) -> io::Result<()> {
    let mut requested = None;
    let mut retried = false;
    loop {
        let frame = read_frame(wire, Version::V2).map_err(io::Error::other)?;
        wire.remaining()?;
        match frame.kind {
            DATA => {
                *displayed = true;
                out.write_all(&frame.payload)?;
                out.flush()?;
            }
            PRESENCE => {
                let p = read_presence(&frame.payload);
                if p.bad_field || p.message.session != seat.session() || p.message.epoch == 0 {
                    return Err(io::Error::other("unexpected session"));
                }
                if view {
                    return Ok(());
                }
                if requested.is_none() {
                    wire.take(p.message.epoch)?;
                    requested = Some(p.message.epoch)
                }
            }
            CONTROL => {
                let Some(epoch) = requested else {
                    return Err(io::Error::other("unsolicited control"));
                };
                let ack = read_control(&frame.payload);
                let msg = ack.message;
                if ack.bad_field || !msg.op.is_empty() {
                    return Err(io::Error::other("invalid control response"));
                }
                if msg.event == "granted" && epoch.checked_add(1) == Some(msg.epoch) {
                    return Ok(());
                }
                if !retried
                    && msg.event == "denied"
                    && msg.epoch > epoch
                    && msg.reason == "invalid or stale epoch"
                {
                    retried = true;
                    wire.take(msg.epoch)?;
                    requested = Some(msg.epoch);
                } else {
                    return Err(io::Error::other("control refused"));
                }
            }
            CLOSE => return Err(io::Error::other("seat closed during attach")),
            _ => {}
        }
    }
}

#[test]
fn view_feedback_limited_and_private() {
    let mut v = ViewInput {
        input: &b"abc\x1d"[..],
        notice: Vec::new(),
        last: None,
        enabled: true,
    };
    let mut b = [0];
    v.read_exact(&mut b).unwrap();
    v.read_exact(&mut b).unwrap();
    assert_eq!(v.notice, [VIEW_TITLE, b"\x07"].concat());
    v.last = Instant::now().checked_sub(Duration::from_secs(3));
    v.read_exact(&mut b).unwrap();
    v.last = None;
    v.read_exact(&mut b).unwrap();
    assert_eq!(b, [pomar_pump::DETACH_KEY]);
    assert_eq!(
        v.notice,
        [VIEW_TITLE, b"\x07", VIEW_TITLE, b"\x07"].concat()
    );
}

#[test]
fn clear_primary_after_leaving_alt_screen() {
    let mut out = Vec::new();
    reset_display(&mut out, false);
    assert!(out.starts_with(b"\x18\x1b[?2026l\x1b[?1049l"));
    assert!(out.ends_with(b"\x1b[0m\x1b[2J\x1b[H"));
}

//! Linux guest PTY owner. Only attach streams already authorized by the launcher.
#![cfg(target_os = "linux")]
pub mod artifact;
mod custody;
pub mod proxy;
mod pty;
pub mod rpc;
mod rpc_input;
mod rpc_queue;
mod sha;
pub use custody::Signals;
use std::os::unix::net::UnixListener;

pub use pomar_frame::Seat;
use pomar_frame::*;
use pomar_termstate::grid::Grid;
use std::{
    collections::VecDeque,
    fs::File,
    io::{self, Read, Write},
    os::{fd::AsRawFd, unix::net::UnixStream},
    process::{Child, Command, ExitStatus},
    time::{Duration, Instant},
};

const LOG: usize = 256 * 1024;
const MAX_CLIENTS: usize = 16;
const MAX_QUEUE: usize = 4 * 1024 * 1024;
const WAIT: Duration = Duration::from_millis(50);
const INPUT: usize = 64 * 1024;

struct Peer {
    stream: UnixStream,
    id: u64,
    input: Vec<u8>,
    out: Vec<u8>,
    pos: usize,
    guard: Option<u64>,
    cursor: u64,
    waiting: Option<Instant>,
    joined: bool,
    closing: bool,
    handshake: Option<Instant>,
    dead: bool,
}
impl Peer {
    fn name(&self) -> String {
        format!("viewer-{}", self.id)
    }
    fn meta(&mut self, m: Message) {
        if self.out.len() + MAX_META + 3 > MAX_QUEUE || write_meta(&mut self.out, &m).is_err() {
            self.dead = true
        }
    }
    fn data(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(MAX_DATA) {
            if self.out.len() + part.len() + 3 > MAX_QUEUE
                || write_frame(&mut self.out, DATA, part).is_err()
            {
                self.dead = true;
                break;
            }
        }
    }
    fn flush(&mut self) {
        if self.pos == self.out.len() {
            return;
        }
        match self.stream.write(&self.out[self.pos..]) {
            Ok(0) => self.dead = true,
            Ok(n) => {
                self.pos += n;
                if self.pos == self.out.len() {
                    self.pos = 0;
                    self.out.clear();
                    if self.out.capacity() > 128 * 1024 {
                        self.out = Vec::new()
                    }
                }
            }
            Err(e) if transient(&e) => {}
            Err(_) => self.dead = true,
        }
    }
    // Never read into the next frame. Reserve a whole DATA frame in the
    // controller queue before any read, including after a coalesced take.
    fn receive(&mut self, seat: Option<&Seat>) -> Option<Frame> {
        let mut buf = [0; 8192];
        loop {
            let want = if self.handshake.is_some() {
                let expected = seat?.preface();
                if !expected.starts_with(&self.input) {
                    self.dead = true;
                    return None;
                }
                if self.input.len() == expected.len() {
                    self.input.clear();
                    self.handshake = None;
                    self.waiting = Some(Instant::now() + WAIT);
                    return None;
                }
                expected.len()
            } else if self.input.len() < 3 {
                3
            } else {
                let n = u16::from_be_bytes([self.input[1], self.input[2]]) as usize;
                if n > MAX_DATA {
                    self.dead = true;
                    return None;
                }
                if self.input.len() == n + 3 {
                    let result = read_frame(&mut self.input.as_slice(), Version::V2);
                    self.input.clear();
                    if self.input.capacity() > 8192 {
                        self.input = Vec::new()
                    }
                    self.dead = result.is_err();
                    return result.ok();
                }
                n + 3
            };
            let limit = buf.len().min(want - self.input.len());
            match self.stream.read(&mut buf[..limit]) {
                Ok(0) => self.dead = true,
                Ok(n) => {
                    self.input.reserve_exact(want - self.input.len());
                    self.input.extend_from_slice(&buf[..n]);
                    continue;
                }
                Err(e) if transient(&e) => return None,
                Err(_) => self.dead = true,
            }
            return None;
        }
    }
}

struct Block {
    seq: u64,
    bytes: Vec<u8>,
}
fn transient(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}
fn pollfd(fd: i32, write: bool) -> libc::pollfd {
    libc::pollfd {
        fd,
        events: libc::POLLIN | if write { libc::POLLOUT } else { 0 },
        revents: 0,
    }
}

/// One owner serializes PTY reads, resize, controller handoff and writes.
pub struct Supervisor {
    seat: Option<Seat>,
    child: Child,
    master: File,
    grid: Grid,
    peers: Vec<Peer>,
    next_id: u64,
    owner: Option<u64>,
    first_sync: bool,
    last_data: Instant,
    epoch: u64,
    log: VecDeque<Block>,
    bytes: usize,
    seq: u64,
    keys: VecDeque<u8>,
    replies: VecDeque<u8>,
    ended: bool,
    exit_fd: Option<File>,
    exit_deadline: Option<Instant>,
    wakeups: u64,
    output_bytes: u64,
    dropped_replies: u64,
    recovered: u64,
    fallback: u64,
    status: Option<ExitStatus>,
}
impl Supervisor {
    pub fn spawn(cmd: Command, cols: u16, rows: u16) -> io::Result<Self> {
        Self::spawn_as(cmd, cols, rows, (1000, 1000))
    }
    /// For tests that run unprivileged. The guest always uses `spawn`.
    #[doc(hidden)]
    pub fn spawn_as(cmd: Command, cols: u16, rows: u16, ids: (u32, u32)) -> io::Result<Self> {
        if cols > MAX_COLS || rows > MAX_ROWS || usize::from(cols) * usize::from(rows) > 16384 {
            return Err(io::Error::other("grid limit"));
        }
        let mut grid = Grid::new(cols.into(), rows.into(), 512).map_err(io::Error::other)?;
        grid.set_repeat_limit(4096);
        let (master, child) = pty::spawn(cmd, cols, rows, ids)?;
        Ok(Self {
            seat: None,
            child,
            master,
            grid,
            peers: Vec::new(),
            next_id: 1,
            owner: None,
            first_sync: false,
            last_data: Instant::now(),
            epoch: 1,
            log: VecDeque::new(),
            bytes: 0,
            seq: 0,
            keys: VecDeque::new(),
            replies: VecDeque::new(),
            ended: false,
            exit_fd: None,
            exit_deadline: None,
            wakeups: 0,
            output_bytes: 0,
            dropped_replies: 0,
            recovered: 0,
            fallback: 0,
            status: None,
        })
    }
    pub fn bind_seat(&mut self, seat: Seat) -> io::Result<()> {
        if self.next_id != 1 || self.seat.is_some() {
            return Err(io::Error::other("already bound"));
        }
        self.seat = Some(seat);
        Ok(())
    }
    pub fn attach(&mut self, stream: UnixStream) -> io::Result<u64> {
        if self.peers.len() >= MAX_CLIENTS || self.ended {
            return Err(io::Error::other("session unavailable"));
        }
        stream.set_nonblocking(true)?;
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| io::Error::other("viewer id exhausted"))?;
        self.peers.push(Peer {
            id,
            stream,
            input: vec![],
            out: vec![],
            pos: 0,
            guard: None,
            cursor: self.seq,
            waiting: self.seat.is_none().then(|| Instant::now() + WAIT),
            joined: false,
            closing: false,
            handshake: self
                .seat
                .as_ref()
                .map(|_| Instant::now() + Duration::from_secs(2)),
            dead: false,
        });
        Ok(id)
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn viewers(&self) -> usize {
        self.peers.len()
    }
    pub fn reply_overflows(&self) -> u64 {
        self.dropped_replies
    }
    pub fn log_bytes(&self) -> usize {
        self.bytes
    }
    /// Successful poll returns with at least one ready descriptor (not timeouts).
    pub fn poll_wakeups(&self) -> u64 {
        self.wakeups
    }
    pub fn output_bytes(&self) -> u64 {
        self.output_bytes
    }
    pub fn recoveries(&self) -> u64 {
        self.recovered
    }
    pub fn fallbacks(&self) -> u64 {
        self.fallback
    }
    fn presence(&mut self) {
        let viewers: Vec<_> = self
            .peers
            .iter()
            .filter(|p| !p.dead && p.joined && !p.closing)
            .map(Peer::name)
            .collect();
        let controller = self
            .owner
            .map(|id| format!("viewer-{id}"))
            .unwrap_or_default();
        for p in &mut self.peers {
            if !p.dead && p.joined && !p.closing {
                p.meta(Message::Presence(PresenceMsg {
                    session: self.seat.as_ref().map_or("guest", Seat::session).into(),
                    viewers: Some(viewers.clone()),
                    controller: controller.clone(),
                    epoch: self.epoch,
                    you: p.name(),
                }))
            }
        }
    }
    fn transfer(&mut self, owner: Option<u64>) -> io::Result<()> {
        self.epoch = self
            .epoch
            .checked_add(1)
            .ok_or_else(|| io::Error::other("epoch exhausted"))?;
        self.owner = owner;
        self.first_sync = owner.is_some();
        // Unwritten bytes must not cross a change of authority.
        self.keys.clear();
        Ok(())
    }
    fn answer(&mut self, i: usize, event: &str, reason: &str) {
        self.peers[i].meta(Message::Control(ControlMsg {
            event: event.into(),
            reason: reason.into(),
            epoch: self.epoch,
            ..Default::default()
        }))
    }
    fn handle(&mut self, i: usize, frame: Frame) -> io::Result<()> {
        let id = self.peers[i].id;
        match frame.kind {
            CLOSE => self.peers[i].dead = true,
            CONTROL => {
                let d = read_control(&frame.payload);
                let op = d.message.op.as_str();
                if d.bad_field
                    || !d.message.event.is_empty()
                    || d.message.epoch != self.epoch
                    || !self.peers[i].joined
                {
                    self.answer(i, "denied", "invalid or stale epoch");
                    return Ok(());
                }
                if let Some(want) = op.strip_prefix("guard-") {
                    if want.parse::<u64>().ok() != Some(self.seq)
                        || self.owner.is_some()
                        || self.ended
                    {
                        self.answer(i, "denied", "screen changed or busy");
                        return Ok(());
                    }
                    self.transfer(Some(id))?;
                    self.peers[i].guard = Some(self.seq);
                    self.answer(i, "granted", "");
                    self.presence();
                    return Ok(());
                }
                match op {
                    "take" if self.owner != Some(id) => self.transfer(Some(id))?,
                    "release" if self.owner == Some(id) => self.transfer(None)?,
                    _ => {
                        self.answer(i, "denied", "invalid ownership transition");
                        return Ok(());
                    }
                }
                self.answer(i, if op == "take" { "granted" } else { "released" }, "");
                self.presence()
            }
            DATA | RESIZE if self.owner != Some(id) => self.answer(i, "denied", "viewer"),
            DATA => {
                if let Some(seq) = self.peers[i].guard.take() {
                    let mut poll = pollfd(self.master.as_raw_fd(), false);
                    if self.seq != seq
                        || self.ended
                        || !self.keys.is_empty()
                        || !self.replies.is_empty()
                        || unsafe { libc::poll(&mut poll, 1, 0) } != 0
                    {
                        self.transfer(None)?;
                        self.answer(i, "denied", "screen changed");
                        self.presence();
                        return Ok(());
                    }
                }
                debug_assert!(self.keys.len() + frame.payload.len() <= INPUT);
                self.keys.extend(frame.payload);
                self.write_input()?;
            }
            RESIZE => {
                let b = &frame.payload;
                let cols = u16::from_be_bytes([b[0], b[1]]);
                let rows = u16::from_be_bytes([b[2], b[3]]);
                if usize::from(cols) * usize::from(rows) > 16384 {
                    self.answer(i, "denied", "grid limit")
                } else {
                    pty::resize(&self.master, cols, rows, self.first_sync)?;
                    self.first_sync = false;
                    self.grid
                        .resize(cols.into(), rows.into())
                        .map_err(io::Error::other)?;
                    // The foreground application redraws on SIGWINCH.
                }
            }
            _ => self.peers[i].dead = true,
        }
        Ok(())
    }
    fn output(&mut self) -> io::Result<()> {
        let mut buf = [0; 4096];
        let n = match self.master.read(&mut buf) {
            Ok(0) => {
                self.ended = true;
                return Ok(());
            }
            Ok(n) => n,
            Err(e) if e.raw_os_error() == Some(libc::EIO) => {
                self.ended = true;
                return Ok(());
            }
            Err(e) if transient(&e) => return Ok(()),
            Err(e) => return Err(e),
        };
        self.last_data = Instant::now();
        self.output_bytes += n as u64;
        let mut bytes = Vec::new();
        self.grid.feed_display(&buf[..n], &mut bytes);
        let (answers, overflow) = self.grid.take_replies();
        if overflow || self.replies.len() + answers.len() > INPUT {
            self.dropped_replies += 1;
            for p in &mut self.peers {
                if !p.dead && p.joined && !p.closing && p.out.len() < MAX_DATA {
                    let _ = write_frame(&mut p.out, NOTICE, b"terminal query replies dropped");
                }
            }
        } else {
            self.replies.extend(answers.bytes());
        }
        if bytes.is_empty() {
            return Ok(());
        }
        self.seq += 1;
        self.bytes += bytes.len();
        self.log.push_back(Block {
            seq: self.seq,
            bytes,
        });
        while self.bytes > LOG || self.log.len() > 1024 {
            self.bytes -= self.log.pop_front().unwrap().bytes.len()
        }
        Ok(())
    }
    fn publish(&mut self) {
        let now = Instant::now();
        let mut snapshot = None;
        let mut joined = vec![];
        for p in &mut self.peers {
            if p.dead || p.handshake.is_some() || p.closing || p.pos < p.out.len() {
                continue;
            }
            if p.waiting.is_none() && self.log.front().is_some_and(|b| b.seq > p.cursor + 1) {
                self.recovered += 1;
                p.waiting = Some(now + WAIT);
            }
            if let Some(deadline) = p.waiting {
                if snapshot.is_none() {
                    snapshot = self.grid.completed_snapshot()
                }
                if snapshot.is_none() && (now >= deadline || self.ended) {
                    self.fallback += 1;
                    snapshot = Some(self.grid.recovery_snapshot());
                }
                if let Some(s) = &snapshot {
                    // Close a stalled synchronized update on an existing viewer.
                    p.data(b"\x1b[?2026l");
                    p.data(s.as_bytes());
                    p.waiting = None;
                    p.cursor = self.seq;
                    p.joined = true;
                    joined.push(p.id)
                }
            } else {
                for block in &self.log {
                    if block.seq > p.cursor {
                        p.data(&block.bytes);
                        p.cursor = block.seq;
                        if p.out.len() >= MAX_DATA {
                            break;
                        }
                    }
                }
            }
        }
        if !joined.is_empty() {
            self.presence();
            for p in &mut self.peers {
                if joined.contains(&p.id) {
                    p.meta(Message::State(AgentState {
                        state: if self.ended { "exited" } else { "running" }.into(),
                        detail: format!(
                            "{} {} {}",
                            self.last_data.elapsed().as_millis(),
                            self.grid.position().0,
                            self.grid.position().1
                        ),
                        seq: self.seq,
                        state_seq: self.epoch,
                        ..Default::default()
                    }))
                }
            }
        }
    }
    fn write_input(&mut self) -> io::Result<()> {
        let q = if !self.replies.is_empty() {
            &mut self.replies
        } else {
            &mut self.keys
        };
        if !q.is_empty() {
            match self.master.write(q.as_slices().0) {
                Ok(n) => {
                    q.drain(..n);
                }
                Err(e) if transient(&e) => {}
                Err(e) if e.raw_os_error() == Some(libc::EIO) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    /// Poll once. The launcher can add streams between calls.
    pub fn tick(&mut self, timeout: Duration) -> io::Result<Option<ExitStatus>> {
        self.step(Some(timeout), None, None)
    }
    /// Dedicated process only. Takes exclusive ownership of child reaping.
    pub fn serve(
        &mut self,
        listener: Option<&UnixListener>,
        signals: &Signals,
    ) -> io::Result<ExitStatus> {
        if let Some(l) = listener {
            l.set_nonblocking(true)?
        }
        loop {
            if let Some(status) = self.step(None, listener, Some(signals))? {
                return Ok(status);
            }
        }
    }
    fn readable(&self, p: &Peer) -> bool {
        !self.ended
            && !p.closing
            && (self.owner != Some(p.id) || self.keys.len() + MAX_DATA <= INPUT)
    }
    fn step(
        &mut self,
        timeout: Option<Duration>,
        listener: Option<&UnixListener>,
        signals: Option<&Signals>,
    ) -> io::Result<Option<ExitStatus>> {
        self.publish();
        let accepting = listener
            .filter(|_| self.peers.len() < MAX_CLIENTS && !self.ended && self.status.is_none());
        // The embedded API has no signalfd. PTY EOF can precede waitability,
        // so use the now-unused master slot to wait for the child's exit.
        // No pidfd is allocated during normal service or a live session.
        let awaiting_exit = self.ended && self.status.is_none() && signals.is_none();
        if awaiting_exit && self.exit_fd.is_none() {
            use std::os::fd::FromRawFd;
            // SAFETY: the unreaped child still owns its PID. This syscall
            // returns a fresh CLOEXEC descriptor or a negative error.
            let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, self.child.id(), 0u32) };
            if fd >= 0 {
                self.exit_fd = Some(unsafe { File::from_raw_fd(fd as i32) });
            }
        }
        let mut fds = vec![
            pollfd(
                if self.ended {
                    self.exit_fd.as_ref().map_or(-1, AsRawFd::as_raw_fd)
                } else {
                    self.master.as_raw_fd()
                },
                !self.ended && (!self.keys.is_empty() || !self.replies.is_empty()),
            ),
            pollfd(accepting.map_or(-1, AsRawFd::as_raw_fd), false),
            pollfd(signals.map_or(-1, |s| s.0.as_raw_fd()), false),
        ];
        let mut deadline = self.exit_deadline;
        for p in &self.peers {
            if let Some(t) = p.handshake.or(p.waiting.filter(|_| p.out.is_empty())) {
                deadline = Some(deadline.map_or(t, |d| d.min(t)));
            }
            let mut fd = pollfd(p.stream.as_raw_fd(), !p.out.is_empty());
            if !self.readable(p) {
                fd.events &= !libc::POLLIN;
            }
            fds.push(fd)
        }
        // Older kernels may lack pidfd_open. Limit only the post-EOF wait.
        let fallback =
            (awaiting_exit && self.exit_fd.is_none()).then_some(Duration::from_millis(20));
        let wait = timeout
            .into_iter()
            .chain(fallback)
            .chain(deadline.map(|d| d.saturating_duration_since(Instant::now())))
            .min();
        let ms = wait.map_or(-1, |w| {
            w.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as i32
        });
        // SAFETY: descriptors and poll array remain live through poll.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, ms) };
        if ready < 0 {
            let e = io::Error::last_os_error();
            if transient(&e) {
                return Ok(None);
            }
            return Err(e);
        }
        self.wakeups += u64::from(ready > 0);
        if !self.ended && fds[0].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
            for _ in 0..16 {
                let seq = self.seq;
                self.output()?;
                if self.ended || self.seq == seq {
                    break;
                }
            }
        }
        let mut drained = true;
        if let Some(sig) = signals {
            if fds[2].revents != 0 && sig.stop()? {
                self.stop()?
            }
            drained = self.reap()?;
        } else if self.status.is_none() {
            self.status = self.child.try_wait()?;
            if self.status.is_some() {
                self.exit_fd = None;
                self.kill_group()?
            }
        }
        if fds[1].revents != 0 {
            if let Some(l) = accepting {
                for _ in self.peers.len()..MAX_CLIENTS {
                    match l.accept() {
                        Ok((s, _)) => {
                            self.attach(s)?;
                        }
                        Err(e) if transient(&e) => break,
                        Err(e) => return Err(e),
                    }
                }
            }
        }
        for (i, fd) in fds[3..].iter().enumerate() {
            if self.peers[i]
                .handshake
                .is_some_and(|d| Instant::now() >= d || self.ended)
                || fd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0
            {
                self.peers[i].dead = true;
                continue;
            }
            if fd.revents & libc::POLLIN != 0 {
                for _ in 0..16 {
                    if !self.readable(&self.peers[i]) || self.peers[i].dead {
                        break;
                    }
                    let Some(frame) = self.peers[i].receive(self.seat.as_ref()) else {
                        break;
                    };
                    self.handle(i, frame)?;
                }
            }
        }
        self.cleanup()?;
        if !self.ended {
            self.write_input()?
        }
        for p in &mut self.peers {
            p.flush()
        }
        self.publish();
        for p in &mut self.peers {
            p.flush()
        }
        self.cleanup()?;
        if self.ended && self.status.is_some() && drained {
            let deadline = *self
                .exit_deadline
                .get_or_insert_with(|| Instant::now() + Duration::from_millis(500));
            if Instant::now() >= deadline {
                self.peers.clear();
                return Ok(self.status);
            }
            for p in &mut self.peers {
                if !p.closing && p.cursor == self.seq && p.waiting.is_none() && p.joined {
                    write_frame(&mut p.out, CLOSE, &[]).map_err(io::Error::other)?;
                    p.closing = true;
                    p.flush();
                }
                if p.closing && p.out.is_empty() {
                    p.dead = true
                }
            }
            self.cleanup()?;
            if self.peers.is_empty() {
                return Ok(self.status);
            }
        }
        Ok(None)
    }
    fn cleanup(&mut self) -> io::Result<()> {
        let count = self.peers.len();
        self.peers.retain(|p| !p.dead);
        if count != self.peers.len() {
            if self
                .owner
                .is_some_and(|id| !self.peers.iter().any(|p| p.id == id))
            {
                self.transfer(None)?
            }
            self.presence()
        }
        Ok(())
    }
}
impl Drop for Supervisor {
    fn drop(&mut self) {
        if self.status.is_none() {
            let _ = self.stop();
            let _ = self.child.wait();
        }
    }
}

#[test]
fn idle_poll_count() {
    // Root drops to the guest's seat user. Anyone else can only stay who they are.
    // SAFETY: these calls cannot fail and touch no memory.
    let ids = match unsafe { (libc::geteuid(), libc::getegid()) } {
        (0, _) => (1000, 1000),
        own => own,
    };
    let mut s = Supervisor::spawn_as(Command::new("/bin/cat"), 80, 24, ids).unwrap();
    let (mut client, server) = UnixStream::pair().unwrap();
    s.attach(server).unwrap();
    s.tick(Duration::ZERO).unwrap();
    let begin = Instant::now();
    let wake = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(550));
        write_frame(&mut client, CLOSE, &[]).unwrap();
    });
    let mut calls = 0;
    while begin.elapsed() < Duration::from_millis(500) {
        // One step issues exactly one poll.
        s.step(None, None, None).unwrap();
        calls += 1;
        assert!(calls <= 2);
    }
    wake.join().unwrap();
    assert!(calls > 0);
}

//! PTY tests. They live in the crate so that they can choose the child's identity.
use crate::Supervisor;
use pomar_frame::*;
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};

// Root drops to the guest's seat user. Anyone else can only stay who they are.
fn ids() -> (u32, u32) {
    // SAFETY: these calls cannot fail and touch no memory.
    match unsafe { (libc::geteuid(), libc::getegid()) } {
        (0, _) => (1000, 1000),
        own => own,
    }
}
fn launch(script: &str) -> Supervisor {
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", script])
        .env_clear()
        .env("PATH", "/usr/bin:/bin");
    Supervisor::spawn_as(cmd, 80, 24, ids()).unwrap()
}
fn tick(s: &mut Supervisor) {
    s.tick(Duration::from_millis(3)).unwrap();
}
fn spin(s: &mut Supervisor, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        tick(s)
    }
}
struct Client {
    wire: UnixStream,
    pending: Vec<u8>,
    data: Vec<u8>,
    presence: PresenceMsg,
    acks: Vec<ControlMsg>,
    states: usize,
    frames: usize,
    closes: usize,
}
impl Client {
    fn new(s: &mut Supervisor) -> Self {
        Self::with_buffer(s, None)
    }
    fn with_buffer(s: &mut Supervisor, size: Option<i32>) -> Self {
        use std::os::fd::AsRawFd;
        let (wire, other) = UnixStream::pair().unwrap();
        if let Some(n) = size {
            // SAFETY: live socket and initialized Linux integer option.
            assert_eq!(
                unsafe {
                    libc::setsockopt(
                        other.as_raw_fd(),
                        libc::SOL_SOCKET,
                        libc::SO_SNDBUF,
                        (&n as *const i32).cast(),
                        4,
                    )
                },
                0
            );
        }
        s.attach(other).unwrap();
        wire.set_nonblocking(true).unwrap();
        Self {
            wire,
            pending: vec![],
            data: vec![],
            presence: PresenceMsg::default(),
            acks: vec![],
            states: 0,
            frames: 0,
            closes: 0,
        }
    }
    fn read(&mut self) {
        let mut bytes = [0; 65536];
        match self.wire.read(&mut bytes) {
            Ok(n) => self.pending.extend_from_slice(&bytes[..n]),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) => panic!("{e}"),
        }
        while self.pending.len() >= 3 {
            let n = 3 + usize::from(u16::from_be_bytes([self.pending[1], self.pending[2]]));
            if self.pending.len() < n {
                break;
            }
            let f = read_frame(&mut &self.pending[..n], Version::V2).unwrap();
            self.pending.drain(..n);
            match f.kind {
                DATA => {
                    self.frames += 1;
                    self.data.extend(f.payload)
                }
                PRESENCE => self.presence = read_presence(&f.payload).message,
                CONTROL => self.acks.push(read_control(&f.payload).message),
                STATE => self.states += 1,
                CLOSE => self.closes += 1,
                _ => {}
            }
        }
    }
    fn has(&self, v: &str) -> bool {
        self.data.windows(v.len()).any(|w| w == v.as_bytes())
    }
    fn until(&mut self, s: &mut Supervisor, ok: impl Fn(&Self) -> bool) {
        let t = Instant::now();
        while !ok(self) {
            tick(s);
            self.read();
            assert!(
                t.elapsed() < Duration::from_secs(5),
                "timeout {:?} state={} data tail={:?}",
                self.acks,
                self.states,
                String::from_utf8_lossy(&self.data[self.data.len().saturating_sub(150)..])
            )
        }
    }
    fn op(&mut self, op: &str, epoch: u64) {
        write_meta(
            &mut self.wire,
            &Message::Control(ControlMsg {
                op: op.into(),
                epoch,
                ..Default::default()
            }),
        )
        .unwrap()
    }
    fn send(&mut self, b: &[u8]) {
        write_frame(&mut self.wire, DATA, b).unwrap()
    }
}

#[test]
fn real_pty_take_transfer_stale_release_detach_and_resume() {
    let mut s=launch("stty -echo; test -t 0 && test -t 1 && test -t 2 || exit 2; echo READY-$(id -u)-$(id -g); while read x; do echo GOT-$x; stty size; done");
    let mut a = Client::new(&mut s);
    let ready = format!("READY-{}-{}", ids().0, ids().1);
    a.until(&mut s, |p| p.has(&ready) && p.states == 1);
    let mut b = Client::new(&mut s);
    b.until(&mut s, |p| p.states == 1);
    assert!(b.has(&ready));
    a.op("take", 1);
    b.until(&mut s, |p| p.presence.epoch == 2);
    assert_eq!(b.presence.controller, "viewer-1");
    b.send(b"bad\n");
    b.op("take", 1);
    b.until(&mut s, |p| p.acks.len() == 2);
    assert!(b.acks.iter().all(|a| a.event == "denied"));
    b.op("take", 2);
    a.until(&mut s, |p| p.presence.epoch == 3);
    a.send(b"old\n");
    a.op("release", 2);
    write_frame(&mut b.wire, RESIZE, &resize_payload(90, 30)).unwrap();
    b.send(b"yes\n");
    a.until(&mut s, |p| p.has("GOT-yes") && p.has("30 90"));
    assert!(!a.has("GOT-old") && !a.has("GOT-bad"));
    b.op("release", 3);
    a.until(&mut s, |p| p.presence.epoch == 4);
    assert_eq!(a.presence.controller, "");
    a.op("take", 4);
    a.until(&mut s, |p| p.presence.epoch == 5);
    drop(a);
    drop(b);
    spin(&mut s, 30);
    assert_eq!((s.viewers(), s.epoch()), (0, 6));
    let mut c = Client::new(&mut s);
    c.until(&mut s, |p| p.states == 1);
    assert!(c.has("GOT-yes"));
    assert_eq!(c.presence.epoch, 6);
}

#[test]
fn detached_and_attached_query_has_one_responder() {
    let mut s = launch(
        r#"stty raw -echo; printf '\033[6n'; answer=$(dd bs=1 count=6 2>/dev/null); test "$answer" = "$(printf '\033[1;1R')" || exit 7; printf READY; dd bs=1 count=1 >/dev/null 2>&1; printf '\033['; sleep .02; printf '6n'; answer=$(dd bs=1 count=6 2>/dev/null); test "$answer" = "$(printf '\033[1;6R')" || exit 8; printf ONCE; key=$(dd bs=1 count=1 2>/dev/null); test "$key" = z && printf DONE; exec cat"#,
    );
    spin(&mut s, 150);
    let mut c = Client::new(&mut s);
    c.until(&mut s, |p| p.has("READY") && p.states == 1);
    c.op("take", 1);
    c.until(&mut s, |p| p.presence.epoch == 2);
    c.send(b"x");
    c.until(&mut s, |p| p.has("ONCE"));
    c.send(b"z");
    c.until(&mut s, |p| p.has("DONE"));
    assert!(!c.has("\x1b[6n"));
}

#[test]
fn stalled_sync_deadline() {
    let mut s = launch(r#"printf '\033[?2026hSTALLED'; exec cat"#);
    spin(&mut s, 80);
    let begin = Instant::now();
    let mut c = Client::new(&mut s);
    c.until(&mut s, |p| p.states == 1);
    assert!(c.has("STALLED"));
    assert_eq!(s.fallbacks(), 1);
    assert!(begin.elapsed() >= Duration::from_millis(49));
}

#[test]
fn large_snapshot_and_lag_recovery() {
    let mut s = launch(
        r#"stty -echo; echo START; read x; head -c 900000 /dev/zero | tr '\000' 'x'; printf '\r\nEND'; exec cat"#,
    );
    let mut c = Client::new(&mut s);
    c.until(&mut s, |p| p.has("START"));
    c.op("take", 1);
    c.until(&mut s, |p| p.presence.epoch == 2);
    write_frame(&mut c.wire, RESIZE, &resize_payload(160, 80)).unwrap();
    tick(&mut s);
    let mut slow = Client::new(&mut s);
    slow.until(&mut s, |p| p.states == 1);
    c.send(b"go\n");
    c.until(&mut s, |p| p.has("END"));
    slow.until(&mut s, |p| p.states >= 2 && p.has("END"));
    assert!(s.recoveries() > 0 && s.log_bytes() <= 262144);
}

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
#[test]
fn pump_detach_key_does_not_end_child() {
    let mut s = launch("echo FIRST; sleep .15; echo LATER; exec cat");
    let (a, b) = UnixStream::pair().unwrap();
    s.attach(b).unwrap();
    let (input, mut key) = UnixStream::pair().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let h = std::thread::spawn(move || {
        let hooks = pomar_pump::Hooks {
            state: Some(Box::new(move |_| {
                let _ = tx.send(());
            })),
            ..Default::default()
        };
        pomar_pump::pump(
            Arc::new(Wire(a)),
            input,
            &mut Vec::new(),
            80,
            24,
            None,
            hooks,
        )
        .unwrap()
    });
    let start = Instant::now();
    while rx.try_recv().is_err() {
        tick(&mut s);
        assert!(start.elapsed().as_secs() < 3)
    }
    key.write_all(&[pomar_pump::DETACH_KEY]).unwrap();
    while !h.is_finished() {
        tick(&mut s);
        assert!(start.elapsed().as_secs() < 4)
    }
    assert!(h.join().unwrap());
    spin(&mut s, 250);
    assert_eq!(s.viewers(), 0);
    let mut c = Client::new(&mut s);
    c.until(&mut s, |p| p.states == 1);
    assert!(c.has("FIRST") && c.has("LATER"));
}

#[test]
fn snapshot_larger_than_frame_and_exit_code() {
    let mut s=Supervisor::spawn_as({
        let mut cmd=Command::new("/bin/sh");
        cmd.args(["-c",r#"stty -echo; python3 -c 'import sys;sys.stdout.write(("\033[31mA\033[32mB"*3000)+"FINISH")'; read line; exit 23"#]);cmd
    },120,60,ids()).unwrap();
    let mut first = Client::new(&mut s);
    first.until(&mut s, |p| p.has("FINISH"));
    let mut second = Client::new(&mut s);
    second.until(&mut s, |p| p.states == 1);
    assert!(second.has("FINISH") && second.data.len() > MAX_DATA && second.frames >= 3);
    second.op("take", 1);
    second.until(&mut s, |p| p.presence.epoch == 2);
    second.send(b"exit\n");
    let start = Instant::now();
    loop {
        if let Some(status) = s.tick(Duration::from_millis(5)).unwrap() {
            assert_eq!(status.code(), Some(23));
            break;
        }
        assert!(start.elapsed().as_secs() < 5);
    }
}

#[test]
fn fragmented_take_and_malformed_viewer_are_isolated() {
    let mut s = launch("stty -echo; echo ONLINE; read line; echo RECEIVED-$line; exec cat");
    let mut c = Client::new(&mut s);
    c.until(&mut s, |p| p.has("ONLINE") && p.states == 1);
    let mut broken = Client::new(&mut s);
    broken.until(&mut s, |p| p.states == 1);
    broken.wire.write_all(&[DATA, 255, 255]).unwrap();
    let mut take = Vec::new();
    write_meta(
        &mut take,
        &Message::Control(ControlMsg {
            op: "take".into(),
            epoch: 1,
            ..Default::default()
        }),
    )
    .unwrap();
    for b in take {
        c.wire.write_all(&[b]).unwrap();
        tick(&mut s);
    }
    c.until(&mut s, |p| p.presence.epoch == 2);
    assert_eq!(s.viewers(), 1);
    c.send(b"ok\n");
    c.until(&mut s, |p| p.has("RECEIVED-ok"));
}

#[test]
fn paste_under_backpressure() {
    let mut s =
        launch("stty raw -echo; printf READY; sleep .1; head -c 262144 | sha256sum; exec cat");
    let mut c = Client::new(&mut s);
    c.until(&mut s, |p| p.has("READY"));
    c.op("take", 1);
    c.until(&mut s, |p| p.presence.epoch == 2);
    let mut sender = c.wire.try_clone().unwrap();
    let h = std::thread::spawn(move || {
        let mut frames = vec![];
        for b in b'0'..=b'7' {
            write_frame(&mut frames, DATA, &vec![b; 32768]).unwrap()
        }
        let mut n = 0;
        let start = Instant::now();
        while n < frames.len() {
            match sender.write(&frames[n..]) {
                Ok(m) => n += m,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(1))
                }
                Err(e) => panic!("{e}"),
            }
            assert!(start.elapsed() < Duration::from_secs(5))
        }
    });
    c.until(&mut s, |p| {
        p.has("efd7d5dc68ac05a37fe58ce3a54338bb2e3be9d8fd30a23e5e19b5015be30184")
    });
    h.join().unwrap();
    assert_eq!(c.acks.len(), 1);
}

#[test]
fn resize_and_release_same_batch() {
    let mut s = launch("exec cat");
    let mut c = Client::new(&mut s);
    c.until(&mut s, |p| p.states == 1);
    c.op("take", 1);
    c.until(&mut s, |p| p.presence.epoch == 2);
    c.data.clear();
    for n in 81..100 {
        write_frame(&mut c.wire, RESIZE, &resize_payload(n, 24)).unwrap()
    }
    c.op("release", 2);
    c.until(&mut s, |p| p.acks.len() == 2);
    assert_eq!(c.acks[1].event, "released");
    assert_eq!(c.states, 1);
    assert!(!c.has("\x1b[2J"));
}

#[test]
fn live_and_late_ignore_c1() {
    use pomar_termstate::grid::Grid;
    let mut s = launch(
        r#"stty -echo; printf READY; read line; printf '\r\033[2K\302\23331mHELLO'; exec cat"#,
    );
    let mut a = Client::new(&mut s);
    a.until(&mut s, |p| p.has("READY"));
    a.op("take", 1);
    a.until(&mut s, |p| p.presence.epoch == 2);
    a.send(b"x\n");
    a.until(&mut s, |p| p.has("31mHELLO"));
    let mut b = Client::new(&mut s);
    b.until(&mut s, |p| p.states == 1);
    for bytes in [&a.data, &b.data] {
        assert!(!bytes
            .windows(2)
            .any(|x| x[0] == 194 && (128..=159).contains(&x[1])));
        let mut grid = Grid::new(80, 24, 0).unwrap();
        grid.feed(bytes);
        grid.feed(b"!");
        assert!(
            grid.screen()[0].starts_with("31mHELLO!"),
            "{:?}",
            grid.screen()
        );
    }
}

#[test]
fn stale_seat_never_gets_data() {
    use crate::Seat;
    let mut s = launch("printf PRIVATE; exec cat");
    s.bind_seat(Seat::new("env", "abc", "run2").unwrap())
        .unwrap();
    let mut c = Client::new(&mut s);
    c.wire.write_all(b"POMAR_SEAT_V1 env abc run1\n").unwrap();
    spin(&mut s, 30);
    c.read();
    assert!(c.data.is_empty());
    assert_eq!(s.viewers(), 0);
    let mut good = Client::new(&mut s);
    for b in b"POMAR_SEAT_V1 env abc run2\n" {
        good.wire.write_all(&[*b]).unwrap();
        tick(&mut s)
    }
    good.until(&mut s, |p| p.has("PRIVATE") && p.states == 1);
    assert_eq!(good.presence.session, "abc")
}

#[test]
fn final_output_before_close() {
    let mut s=launch("stty -echo; printf READY; read x; head -c 98304 /dev/zero | tr '\\000' Z; printf END; exit 19");
    let mut c = Client::with_buffer(&mut s, Some(4096));
    c.until(&mut s, |p| p.has("READY"));
    c.op("take", 1);
    c.until(&mut s, |p| p.presence.epoch == 2);
    c.data.clear();
    c.send(b"go\n");
    let start = Instant::now();
    loop {
        let status = s.tick(Duration::from_millis(5)).unwrap();
        if start.elapsed() > Duration::from_millis(80) {
            c.read()
        }
        if let Some(x) = status {
            assert_eq!(x.code(), Some(19));
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(2))
    }
    for _ in 0..4 {
        c.read()
    }
    assert_eq!(c.data.iter().filter(|b| **b == b'Z').count(), 98304);
    assert!(c.data.ends_with(b"END"));
    assert_eq!(c.closes, 1)
}

#[test]
fn pipelined_take_checks_epoch_before_data() {
    let mut s = launch("stty -echo; printf READY; while read line; do echo GOT-$line; done");
    let mut a = Client::new(&mut s);
    a.until(&mut s, |p| p.has("READY"));
    let mut b = Client::new(&mut s);
    b.until(&mut s, |p| p.states == 1);
    a.op("take", 1);
    b.until(&mut s, |p| p.presence.epoch == 2);
    for (epoch, data) in [(1, b"bad\n".as_slice()), (2, b"good\n".as_slice())] {
        let mut batch = vec![];
        write_meta(
            &mut batch,
            &Message::Control(ControlMsg {
                op: "take".into(),
                epoch,
                ..Default::default()
            }),
        )
        .unwrap();
        write_frame(&mut batch, DATA, data).unwrap();
        b.wire.write_all(&batch).unwrap();
    }
    b.until(&mut s, |p| p.has("GOT-good"));
    assert!(!b.has("GOT-bad"));
    assert_eq!(
        b.acks.iter().map(|a| a.event.as_str()).collect::<Vec<_>>(),
        ["denied", "denied", "granted"]
    );
    a.send(b"old\n");
    b.send(b"new\n");
    b.until(&mut s, |p| p.has("GOT-new"));
    assert!(!b.has("GOT-old"));
}

#[test]
fn blocked_reader_cannot_hold_exit() {
    let mut s = launch(
        "stty -echo; printf READY; read x; head -c 100000 /dev/zero | tr '\\000' X; exit 17",
    );
    let mut c = Client::with_buffer(&mut s, Some(4096));
    c.until(&mut s, |p| p.has("READY"));
    c.op("take", 1);
    c.until(&mut s, |p| p.presence.epoch == 2);
    c.send(b"go\n");
    let start = Instant::now();
    loop {
        if let Some(status) = s.tick(Duration::from_secs(2)).unwrap() {
            assert_eq!(status.code(), Some(17));
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(2));
    }
    assert!(
        start.elapsed() >= Duration::from_millis(490) && start.elapsed() < Duration::from_secs(2)
    );
}

#[test]
fn unjoined_peer_does_not_delay_exit() {
    let mut s = launch("sleep .1; exit 12");
    s.bind_seat(crate::Seat::new("a", "b", "c").unwrap())
        .unwrap();
    let mut c = Client::new(&mut s);
    c.wire.write_all(b"POMAR_").unwrap();
    let start = Instant::now();
    loop {
        if let Some(status) = s.tick(Duration::from_millis(20)).unwrap() {
            assert_eq!(status.code(), Some(12));
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(1))
    }
    c.read();
    assert!(c.data.is_empty());
}

#[test]
fn eof_before_child_exit_does_not_sleep_for_caller_timeout() {
    // No signalfd in embedded tick(). Close every PTY fd while the leader
    // stays alive for a moment, forcing EOF before try_wait can reap it.
    let mut s = launch("trap '' HUP; exec </dev/null >/dev/null 2>&1; sleep 0.15; exit 23");
    let start = Instant::now();
    loop {
        let result = s.tick(Duration::from_secs(3)).unwrap();
        assert!(start.elapsed() < Duration::from_secs(2));
        if let Some(status) = result {
            assert_eq!(status.code(), Some(23));
            break;
        }
    }
}

#[test]
fn same_size_controller_transfer_redraws_idle_foreground() {
    // A shell blocked in `read` can hold the trap until input arrives. Between
    // short sleeps it runs the trap promptly and still produces no output.
    let mut s =
        launch("trap 'echo REDRAW; stty size' WINCH; echo READY; while :; do sleep .05; done");
    let mut a = Client::new(&mut s);
    a.until(&mut s, |p| p.has("READY") && p.states == 1);
    a.op("take", 1);
    a.until(&mut s, |p| p.presence.epoch == 2);
    let mut b = Client::new(&mut s);
    b.until(&mut s, |p| p.states == 1);
    b.op("take", 2);
    b.until(&mut s, |p| p.presence.epoch == 3);
    write_frame(&mut b.wire, RESIZE, &resize_payload(80, 24)).unwrap();
    b.until(&mut s, |p| p.has("REDRAW") && p.has("24 80"));
}

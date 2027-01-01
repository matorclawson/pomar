//! Configurable guest loopback routes. One bounded, independent poll loop.
use super::*;
use std::{
    net::{Shutdown, TcpListener, TcpStream},
    os::fd::FromRawFd,
};
use std::{os::unix::fs::MetadataExt, path::Path};
pub const DEFAULTS: [&str; 2] = [
    "127.0.0.1:7070=/run/pomar/goproxy.sock:/run/pomar/go.ready",
    "127.0.0.1:7072=/run/pomar/egress.sock:/run/pomar/egress.ready",
];
pub struct Route {
    addr: std::net::SocketAddr,
    path: String,
    ready: Option<String>,
}
impl Route {
    pub fn parse(spec: &str) -> io::Result<Self> {
        let invalid = || io::Error::other("expected loopback:port=/socket[:/ready]");
        let (addr, target) = spec.split_once('=').ok_or_else(invalid)?;
        if !pomar_guest::valid_listen_address(addr) {
            return Err(invalid());
        }
        let addr: std::net::SocketAddr = addr.parse().map_err(|_| invalid())?;
        let (path, ready) = target
            .split_once(':')
            .map_or((target, None), |(p, r)| (p, Some(r.to_owned())));
        if addr.port() == 0
            || !Path::new(path).is_absolute()
            || path.len() >= 108
            || ready
                .as_ref()
                .is_some_and(|r| !Path::new(r).is_absolute() || r.contains(':') || r == path)
        {
            return Err(invalid());
        }
        Ok(Self {
            addr,
            path: path.into(),
            ready,
        })
    }
    pub fn port(&self) -> u16 {
        self.addr.port()
    }
    pub fn addr(&self) -> std::net::SocketAddr {
        self.addr
    }
}
struct Mark(String, u64, u64);
impl Drop for Mark {
    fn drop(&mut self) {
        if std::fs::symlink_metadata(&self.0).is_ok_and(|m| (m.dev(), m.ino()) == (self.1, self.2))
        {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}
// Drop our marker files before releasing the exclusive directory lease.
pub struct Ready {
    marks: Vec<Mark>,
    _lease: Option<File>,
}
fn runtime_lease(routes: &[Route]) -> io::Result<Option<File>> {
    use std::os::unix::fs::OpenOptionsExt;
    let reserved = |name: &str| matches!(name, "/run/pomar/go.ready" | "/run/pomar/egress.ready");
    let mut paths = routes
        .iter()
        .filter_map(|r| r.ready.as_deref())
        .filter(|p| reserved(p))
        .peekable();
    if paths.peek().is_none() {
        return Ok(None);
    }
    let dir = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open("/run/pomar")?;
    let parent = dir.metadata()?;
    if parent.uid() != 0 || parent.mode() & 0o777 != 0o700 {
        return Err(io::Error::other("expected private root-owned /run/pomar"));
    }
    dir.try_lock().map_err(io::Error::other)?;
    // A killed supervisor cannot run Drop. Reclaim only the two reserved,
    // empty, root-owned leaves in the trusted launcher directory.
    for path in paths {
        match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Ok(m) if m.is_file() && m.uid() == 0 && m.nlink() == 1 && m.len() == 0 => {
                std::fs::remove_file(path)?
            }
            Ok(_) => return Err(io::Error::other("unexpected readiness entry")),
            Err(e) => return Err(e),
        }
    }
    Ok(Some(dir))
}
impl Ready {
    fn publish(routes: &[Route]) -> io::Result<Self> {
        let mut marks = Self {
            marks: vec![],
            _lease: runtime_lease(routes)?,
        };
        for path in routes.iter().filter_map(|r| r.ready.as_ref()) {
            // Empty markers are complete at O_EXCL creation. Never truncate
            // a preexisting file or follow a symlink. Parent is launcher-owned.
            let file = File::create_new(path)?;
            let m = file.metadata()?;
            marks.marks.push(Mark(path.clone(), m.dev(), m.ino()));
        }
        Ok(marks)
    }
}
const LIMIT: usize = 16;
const IDLE: Duration = Duration::from_secs(120);
fn connect(path: &str) -> io::Result<(UnixStream, bool)> {
    // SAFETY: fixed local paths, zero-terminated within sockaddr_un.
    unsafe {
        let mut addr: libc::sockaddr_un = std::mem::zeroed();
        addr.sun_family = libc::AF_UNIX as _;
        if path.len() >= addr.sun_path.len() {
            return Err(io::Error::other("path too long"));
        }
        for (p, b) in addr.sun_path.iter_mut().zip(path.bytes()) {
            *p = b as _
        }
        let fd = libc::socket(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            0,
        );
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let s = UnixStream::from_raw_fd(fd);
        if libc::connect(
            fd,
            (&addr as *const libc::sockaddr_un).cast(),
            std::mem::size_of_val(&addr) as _,
        ) < 0
        {
            let e = io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::EINPROGRESS) {
                return Ok((s, true));
            }
            return Err(e);
        }
        Ok((s, false))
    }
}
#[derive(Default)]
struct Pipe {
    #[cfg(test)]
    short_write_limit: Option<usize>,
    buf: VecDeque<u8>,
    eof: bool,
    hung_up: bool,
}
impl Pipe {
    fn pump(
        &mut self,
        mut src: impl Read,
        mut dst: impl Write,
        shutdown: impl FnOnce() -> io::Result<()>,
        expiry: &mut Instant,
    ) -> io::Result<()> {
        if self.eof {
            return Ok(());
        }
        if self.buf.is_empty() {
            let mut chunk = [0; 8192];
            match src.read(&mut chunk) {
                Ok(0) => {
                    self.eof = true;
                    return shutdown();
                }
                Ok(n) => self.buf.extend(&chunk[..n]),
                Err(e) if transient(&e) => return Ok(()),
                Err(e) => return Err(e),
            }
        }
        let bytes = self.buf.as_slices().0;
        #[cfg(test)]
        let bytes = &bytes[..bytes
            .len()
            .min(self.short_write_limit.unwrap_or(usize::MAX))];
        match dst.write(bytes) {
            Ok(0) => Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                self.buf.drain(..n);
                *expiry = Instant::now() + IDLE;
                Ok(())
            }
            Err(e) if transient(&e) => Ok(()),
            Err(e) => Err(e),
        }
    }
    fn descriptor(&self, fd: i32, reverse: &Pipe) -> libc::pollfd {
        let mut d = pollfd(fd, !reverse.buf.is_empty());
        if self.eof || !self.buf.is_empty() {
            d.events &= !libc::POLLIN
        }
        // Keep idle descriptors in poll to catch asynchronous resets. Once
        // HUP has already fired, suppress its level-triggered wakeups only
        // while the remaining data waits for the opposite socket to drain.
        if self.hung_up && d.events == 0 {
            d.fd = -1
        }
        d
    }
}
struct Link {
    tcp: TcpStream,
    unix: UnixStream,
    up: Pipe,
    down: Pipe,
    expiry: Instant,
}
impl Link {
    fn new(tcp: TcpStream, unix: UnixStream) -> io::Result<Self> {
        tcp.set_nonblocking(true)?;
        unix.set_nonblocking(true)?;
        Ok(Self {
            tcp,
            unix,
            up: Pipe::default(),
            down: Pipe::default(),
            expiry: Instant::now() + IDLE,
        })
    }
    fn on_events(&mut self, tcp: i16, unix: i16) -> io::Result<bool> {
        if (tcp | unix) & (libc::POLLERR | libc::POLLNVAL) != 0 {
            return Ok(false);
        }
        self.up.hung_up |= tcp & libc::POLLHUP != 0;
        self.down.hung_up |= unix & libc::POLLHUP != 0;
        if self.up.eof && self.up.hung_up || self.down.eof && self.down.hung_up {
            return Ok(false);
        }
        // HUP can accompany readable data. Consume it and drain any short
        // write before treating read(0) as the end of that direction.
        let live = self.pump()?;
        Ok(live && !(self.up.hung_up && self.up.eof || self.down.hung_up && self.down.eof))
    }
    fn pump(&mut self) -> io::Result<bool> {
        self.up.pump(
            &self.tcp,
            &self.unix,
            || self.unix.shutdown(Shutdown::Write),
            &mut self.expiry,
        )?;
        self.down.pump(
            &self.unix,
            &self.tcp,
            || self.tcp.shutdown(Shutdown::Write),
            &mut self.expiry,
        )?;
        Ok(!(self.up.eof && self.down.eof))
    }
}

// Linux Unix-stream EAGAIN means the accept queue is full. No connect
// is pending on that fd. Preserve the TCP side and retry on a fresh fd.
struct Dial {
    tcp: TcpStream,
    route: usize,
    socket: Option<UnixStream>,
    retry: Instant,
    expires: Instant,
    delay: Duration,
}
impl Dial {
    fn new(tcp: TcpStream, route: usize) -> Self {
        let now = Instant::now();
        Self {
            tcp,
            route,
            socket: None,
            retry: now,
            expires: now + Duration::from_secs(3),
            delay: Duration::from_millis(2),
        }
    }
    fn wake(&self) -> Instant {
        if self.socket.is_some() {
            self.expires
        } else {
            self.retry.min(self.expires)
        }
    }
    fn advance(
        &mut self,
        events: i16,
        dial: impl FnOnce() -> io::Result<(UnixStream, bool)>,
    ) -> io::Result<Option<UnixStream>> {
        let now = Instant::now();
        if now >= self.expires {
            return Err(io::ErrorKind::TimedOut.into());
        }
        if let Some(s) = &self.socket {
            if events == 0 {
                return Ok(None);
            }
            if let Some(e) = s.take_error()? {
                return Err(e);
            }
            if events & libc::POLLOUT == 0 {
                return Err(io::ErrorKind::ConnectionAborted.into());
            }
            return Ok(self.socket.take());
        }
        if now < self.retry {
            return Ok(None);
        }
        match dial() {
            Ok((s, false)) => Ok(Some(s)),
            Ok((s, true)) => {
                self.socket = Some(s);
                Ok(None)
            }
            Err(e) if transient(&e) => {
                self.retry = now + self.delay;
                self.delay = (self.delay * 2).min(Duration::from_millis(32));
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
}
fn run(listeners: Vec<TcpListener>, routes: Vec<Route>) -> io::Result<()> {
    let mut links: Vec<Link> = vec![];
    let mut dials: Vec<Dial> = vec![];
    loop {
        let count = links.len() + dials.len();
        let mut fds: Vec<_> = listeners
            .iter()
            .map(|l| pollfd(if count < LIMIT { l.as_raw_fd() } else { -1 }, false))
            .collect();
        for l in &links {
            fds.push(l.up.descriptor(l.tcp.as_raw_fd(), &l.down));
            fds.push(l.down.descriptor(l.unix.as_raw_fd(), &l.up));
        }
        let base = fds.len();
        for d in &dials {
            fds.push(libc::pollfd {
                fd: d.socket.as_ref().map_or(-1, AsRawFd::as_raw_fd),
                events: libc::POLLOUT,
                revents: 0,
            })
        }
        let timeout = links
            .iter()
            .map(|l| l.expiry)
            .chain(dials.iter().map(Dial::wake))
            .min()
            .map_or(-1, |d| {
                d.saturating_duration_since(Instant::now())
                    .as_nanos()
                    .div_ceil(1_000_000) as i32
            });
        // SAFETY: this thread owns every descriptor until poll returns.
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout) } < 0 {
            let e = io::Error::last_os_error();
            if transient(&e) {
                continue;
            }
            return Err(e);
        }
        for i in (0..links.len()).rev() {
            let j = listeners.len() + 2 * i;
            let ready = fds[j].revents != 0 || fds[j + 1].revents != 0;
            if links[i].expiry <= Instant::now()
                || ready
                    && !links[i]
                        .on_events(fds[j].revents, fds[j + 1].revents)
                        .unwrap_or(false)
            {
                links.swap_remove(i);
            }
        }
        for i in (0..dials.len()).rev() {
            let r = &routes[dials[i].route];
            match dials[i].advance(fds[base + i].revents, || connect(&r.path)) {
                Ok(None) => {}
                Ok(Some(s)) => links.push(Link::new(dials.swap_remove(i).tcp, s)?),
                Err(e) => {
                    dials.swap_remove(i);
                    eprintln!("proxy {} connect: {e}", r.addr)
                }
            }
        }
        for (i, l) in listeners.iter().enumerate() {
            if links.len() + dials.len() == LIMIT || fds[i].revents == 0 {
                continue;
            }
            match l.accept() {
                Ok((tcp, _)) => dials.push(Dial::new(tcp, i)),
                Err(e) if transient(&e) => {}
                Err(e) => return Err(e),
            }
        }
    }
}
pub fn start(routes: Vec<Route>) -> io::Result<Ready> {
    if routes.len() > 16 {
        return Err(io::Error::other("too many routes"));
    }
    let mut listeners = vec![];
    for r in &routes {
        let l = TcpListener::bind(r.addr)?;
        l.set_nonblocking(true)?;
        listeners.push(l);
    }
    let ready = Ready::publish(&routes)?;
    if !listeners.is_empty() {
        std::thread::Builder::new()
            .name("proxy".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                if let Err(e) = run(listeners, routes) {
                    eprintln!("proxy stopped: {e}")
                }
            })?;
    }
    Ok(ready)
}
#[test]
fn backlog_and_pending() -> io::Result<()> {
    let l = TcpListener::bind("127.0.0.1:0")?;
    let mut d = Dial::new(TcpStream::connect(l.local_addr()?)?, 0);
    assert!(d
        .advance(0, || Err(io::Error::from_raw_os_error(libc::EAGAIN)))?
        .is_none());
    d.retry = d.expires;
    assert!(d.advance(0, || panic!())?.is_none());

    d.retry = Instant::now();
    let (s, _peer) = UnixStream::pair()?;
    assert!(d.advance(0, || Ok((s, true)))?.is_none());
    assert!(d.advance(0, || panic!())?.is_none());
    assert!(d.advance(libc::POLLOUT, || panic!())?.is_some());
    d.expires = Instant::now();
    assert_eq!(
        d.advance(0, || panic!()).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    Ok(())
}
#[test]
fn relay_half_close() -> io::Result<()> {
    let l = TcpListener::bind("127.0.0.1:0")?;
    let mut client = TcpStream::connect(l.local_addr()?)?;
    let (mut server, u) = UnixStream::pair()?;
    let mut link = Link::new(l.accept()?.0, u)?;
    client.write_all(b"request")?;
    client.shutdown(Shutdown::Write)?;
    for _ in 0..3 {
        link.pump()?;
    }
    let mut request = String::new();
    server.read_to_string(&mut request)?;
    assert_eq!(request, "request");
    server.write_all(b"response")?;
    server.shutdown(Shutdown::Write)?;
    for _ in 0..3 {
        link.pump()?;
    }
    let mut response = String::new();
    client.read_to_string(&mut response)?;
    assert_eq!(response, "response");
    Ok(())
}

#[test]
fn routes_and_marker_rollback() -> io::Result<()> {
    for spec in [
        "0.0.0.0:7070=/s",
        "127.0.0.1:1=s",
        "127.0.0.1:0=/s",
        "127.0.0.1:2=/s:relative",
    ] {
        assert!(Route::parse(spec).is_err())
    }
    let base = std::env::temp_dir().join(format!("ready-{}", std::process::id()));
    std::fs::create_dir(&base)?;
    let first = base.join("first");
    let existing = base.join("existing");
    std::fs::write(&existing, b"keep")?;
    let routes = [
        Route::parse(&format!("127.0.0.1:7070=/s:{}", first.display()))?,
        Route::parse(&format!("127.0.0.1:7071=/n:{}", existing.display()))?,
    ];
    assert!(Ready::publish(&routes).is_err());
    assert!(!first.exists());
    assert_eq!(std::fs::read(&existing)?, b"keep");
    std::fs::remove_dir_all(base)
}

#[test]
fn partial_writes_preserve_tail_and_defer_fin() -> io::Result<()> {
    use std::cell::Cell;
    struct Short(Vec<u8>, usize);
    impl Write for Short {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.1 += 1;
            if self.1 == 2 {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let n = b.len().min(3);
            self.0.extend_from_slice(&b[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut p = Pipe::default();
    let mut src = b"abcdefgh".as_slice();
    let mut out = Short(vec![], 0);
    let closed = Cell::new(0);
    let mut expiry = Instant::now();
    for i in 0..5 {
        p.pump(
            &mut src,
            &mut out,
            || {
                closed.set(closed.get() + 1);
                Ok(())
            },
            &mut expiry,
        )?;
        assert_eq!(closed.get(), usize::from(i == 4));
        if i < 3 {
            let d = p.descriptor(42, &Pipe::default());
            assert_eq!((d.fd, d.events), (42, 0));
            assert_ne!(Pipe::default().descriptor(43, &p).events & libc::POLLOUT, 0);
        }
    }
    assert_eq!(out.0, b"abcdefgh");
    Ok(())
}

#[test]
fn reset_after_request_fin_releases_slot() -> io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let client = TcpStream::connect(listener.local_addr()?)?;
    let (u, _peer) = UnixStream::pair()?;
    let mut link = Link::new(listener.accept()?.0, u)?;
    client.shutdown(Shutdown::Write)?;
    let mut fd = pollfd(link.tcp.as_raw_fd(), false);
    // SAFETY: a single live descriptor and pollfd.
    assert_eq!(unsafe { libc::poll(&mut fd, 1, 2000) }, 1);
    assert!(link.on_events(fd.revents, 0)?);
    let mut idle = link.up.descriptor(link.tcp.as_raw_fd(), &link.down);
    assert_eq!(idle.events, 0);
    assert_eq!(idle.fd, link.tcp.as_raw_fd());
    let linger = libc::linger {
        l_onoff: 1,
        l_linger: 0,
    };
    // SAFETY: the kernel copies this initialized linger option.
    assert_eq!(
        unsafe {
            libc::setsockopt(
                client.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_LINGER,
                (&linger as *const libc::linger).cast(),
                std::mem::size_of_val(&linger) as _,
            )
        },
        0
    );
    drop(client);
    assert_eq!(unsafe { libc::poll(&mut idle, 1, 2000) }, 1);
    assert!(!link.on_events(idle.revents, 0)?);
    Ok(())
}

#[test]
fn close_drains_three_chunks_under_short_writes() -> io::Result<()> {
    let l = TcpListener::bind("127.0.0.1:0")?;
    let mut client = TcpStream::connect(l.local_addr()?)?;
    client.set_read_timeout(Some(Duration::from_secs(3)))?;
    let (mut server, u) = UnixStream::pair()?;
    let mut link = Link::new(l.accept()?.0, u)?;
    link.down.short_write_limit = Some(1024);
    let tick = |link: &mut Link| -> io::Result<bool> {
        let mut fds = [
            link.up.descriptor(link.tcp.as_raw_fd(), &link.down),
            link.down.descriptor(link.unix.as_raw_fd(), &link.up),
        ];
        // SAFETY: both sockets and entries remain live during poll.
        assert!(unsafe { libc::poll(fds.as_mut_ptr(), 2, 3000) } > 0);
        link.on_events(fds[0].revents, fds[1].revents)
    };
    client.shutdown(Shutdown::Write)?;
    assert!(tick(&mut link)? && link.up.eof);
    let expected: Vec<u8> = (0..24576).map(|i| (i % 251) as u8).collect();
    for chunk in expected.chunks(8192) {
        server.write_all(chunk)?
    }
    // A child another test is forking can briefly hold a copy of this socket,
    // which would delay the hang-up if the socket were only dropped.
    server.shutdown(Shutdown::Both)?;
    drop(server);
    let mut received = Vec::new();
    for i in 0..24 {
        assert!(tick(&mut link)?);
        assert!(link.down.hung_up);
        if i % 8 == 0 {
            assert_eq!(link.down.buf.len(), 7168);
        }
        if i % 4 == 3 {
            let mut part = [0; 4096];
            client.read_exact(&mut part)?;
            received.extend_from_slice(&part);
        }
    }
    assert_eq!(received, expected);
    assert!(!tick(&mut link)?);
    assert_eq!(client.read(&mut [0])?, 0);
    Ok(())
}

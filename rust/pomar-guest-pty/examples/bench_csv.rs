//! No new registry dependencies. All measurements use this workspace's implementations.
use pomar_image::{file_kind::FileEffect, whiteout::ListedEntry};
use pomar_termstate::grid::Grid;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    collections::BTreeMap,
    fs::{self, File},
    hint::black_box,
    io::Write,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Instant,
};
const M: usize = 1 << 20;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicUsize = AtomicUsize::new(0);
struct Count;
#[global_allocator]
static ALLOC: Count = Count;
fn account(n: usize) {
    CALLS.fetch_add(1, Relaxed);
    PEAK.fetch_max(LIVE.fetch_add(n, Relaxed) + n, Relaxed);
}
// SAFETY: System gets each original pointer, size and layout unchanged.
// Accounting never allocates and failed reallocations retain their old charge.
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if !p.is_null() {
            account(l.size())
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = System.realloc(p, l, n);
        if !q.is_null() {
            LIVE.fetch_sub(l.size(), Relaxed);
            account(n)
        }
        q
    }
}
fn usage() -> libc::rusage {
    // SAFETY: getrusage initializes the supplied struct before use.
    unsafe {
        let mut u = std::mem::zeroed();
        assert_eq!(libc::getrusage(libc::RUSAGE_SELF, &mut u), 0);
        u
    }
}
fn ms(t: libc::timeval) -> f64 {
    t.tv_sec as f64 * 1000. + t.tv_usec as f64 / 1000.
}
fn rss(u: &libc::rusage) -> i64 {
    u.ru_maxrss / if cfg!(target_os = "macos") { 1024 } else { 1 }
}
struct Bench {
    scale: File,
    life: File,
    start: Instant,
    covered: u128,
}
impl Bench {
    fn run(
        &mut self,
        suite: &str,
        variant: &str,
        n: usize,
        reps: usize,
        bytes: usize,
        mut f: impl FnMut(),
    ) -> f64 {
        let mut samples = Vec::with_capacity(reps);
        let a = usage();
        let calls = CALLS.load(Relaxed);
        PEAK.store(LIVE.load(Relaxed), Relaxed);
        let t = Instant::now();
        for _ in 0..reps {
            let x = Instant::now();
            f();
            samples.push(x.elapsed().as_nanos())
        }
        let ns = t.elapsed().as_nanos();
        let peak = PEAK.load(Relaxed).div_ceil(1024);
        let calls = CALLS.load(Relaxed) - calls;
        let b = usage();
        let cpu = ms(b.ru_utime) + ms(b.ru_stime) - ms(a.ru_utime) - ms(a.ru_stime);
        samples.sort_unstable();
        let q = |p: usize| samples[(p * reps).div_ceil(100) - 1] as f64 / 1000.;
        let stream = matches!(suite, "guestd_fanout" | "termstate_feed");
        let units = if stream { "MiB/s" } else { "ops/s" };
        let rate = if stream {
            (bytes * reps) as f64 / M as f64
        } else {
            reps as f64
        } * 1e9
            / ns as f64;
        writeln!(self.scale,"{suite},{},{n},{variant},{reps},{ns},{:.6},{cpu:.6},{:.3},{:.3},{:.3},{},{},{rate:.6},{units},{calls},{peak}",std::env::consts::OS,ns as f64/1e6,q(50),q(99),q(100),rss(&b),bytes*reps).unwrap();
        self.stage(&format!("{suite}_{variant}_{n}"), t, ns);
        rate
    }
    fn stage(&mut self, name: &str, t: Instant, ns: u128) {
        self.covered += ns;
        writeln!(
            self.life,
            "{name},{},{ns},0",
            t.duration_since(self.start).as_nanos()
        )
        .unwrap();
    }
}
fn portable(b: &mut Bench) {
    for n in [100, 1000, 10000, 50000] {
        let paths: BTreeMap<_, _> = (0..n)
            .map(|i| (format!("dir/{i:05}").into_bytes(), ()))
            .collect();
        let e = ListedEntry::new(b"dir/.wh.00042", b'0', 0);
        assert!(e.refusal().is_none());
        b.run("whiteout_visit", "indexed", n, 101, 0, || {
            let mut k = 0;
            e.visit_effects(black_box(&paths), |p, v| {
                assert_eq!(p, b"dir/00042");
                assert_eq!(v, FileEffect::Remove);
                k += 1
            });
            assert_eq!(k, 1);
        });
        b.run("whiteout_visit", "scalar", n, 101, 0, || {
            let mut k = 0;
            for p in black_box(&paths).keys() {
                if e.effect_on(p) != FileEffect::Preserve {
                    assert_eq!(p, b"dir/00042");
                    k += 1
                }
            }
            assert_eq!(k, 1);
        });
    }
    let pattern = b"\x1b[1;1H\x1b[38;2;42;97;230mPomar status: running\x1b[0m\x1b[K";
    let block: Vec<_> = pattern.iter().copied().cycle().take(65536).collect();
    for n in [1, 10, 50] {
        let mut grid = Grid::new(120, 40, 512).unwrap();
        b.run("termstate_feed", "truecolor", n, 1, n * M, || {
            for _ in 0..n * 16 {
                grid.feed(black_box(&block));
            }
            black_box(&grid);
        });
    }
    for n in [256, 4096, 32768, 65536] {
        let mut h = vec![b'x'; n];
        h[n - 4..].copy_from_slice(b"\r\n\r\n");
        for step in [1, 4096] {
            b.run(
                "session_http_scan",
                &format!("fragment{step}"),
                n,
                101,
                n,
                || {
                    let mut cursor = 0;
                    let mut found = None;
                    for i in (0..n).step_by(step) {
                        found = pomar_session::scan_header_end(
                            black_box(&h[..(i + step).min(n)]),
                            &mut cursor,
                        );
                    }
                    assert_eq!(found, Some(n - 4));
                    assert_eq!(cursor, n - 4);
                },
            );
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use pomar_guest_pty::Supervisor;
    use std::time::Duration;
    use std::{
        io::Read,
        os::{
            fd::AsRawFd,
            unix::{net::UnixStream, process::CommandExt},
        },
        process::Command,
    };
    fn current_rss() -> usize {
        fs::read_to_string("/proc/self/status")
            .unwrap()
            .lines()
            .find(|s| s.starts_with("VmRSS:"))
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap()
    }
    pub fn idle(b: &mut Bench, file: &mut File) -> u64 {
        let mut s = Supervisor::spawn(Command::new("/bin/cat"), 80, 24).unwrap();
        let mut first = 0;
        for window in [500, 5000] {
            let from = current_rss();
            let a = usage();
            let polls = s.poll_wakeups();
            let start = Instant::now();
            let duration = Duration::from_millis(window);
            while let Some(left) = duration.checked_sub(start.elapsed()) {
                assert!(s.tick(left).unwrap().is_none());
            }
            let ns = start.elapsed().as_nanos();
            let z = usage();
            let wake = s.poll_wakeups() - polls;
            if window == 500 {
                first = wake
            }
            writeln!(
                file,
                "supervisor_cat,linux,{:.6},{wake},{},{},{:.6},{:.6},{from},{}",
                ns as f64 / 1e6,
                z.ru_nvcsw - a.ru_nvcsw,
                z.ru_nivcsw - a.ru_nivcsw,
                ms(z.ru_utime) - ms(a.ru_utime),
                ms(z.ru_stime) - ms(a.ru_stime),
                current_rss()
            )
            .unwrap();
            b.stage(&format!("idle_{window}"), start, ns);
        }
        first
    }
    struct Viewer {
        socket: UnixStream,
        pending: Vec<u8>,
        joined: bool,
        count: usize,
        closed: bool,
    }
    impl Viewer {
        fn drain(&mut self) {
            let mut buf = [0; 65536];
            loop {
                match self.socket.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => self.pending.extend_from_slice(&buf[..n]),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(e) => panic!("{e}"),
                }
            }
            let mut pos = 0;
            while self.pending.len() - pos >= 3 {
                let h = &self.pending[pos..];
                let n = u16::from_be_bytes([h[1], h[2]]) as usize;
                if h.len() < n + 3 {
                    break;
                }
                match h[0] {
                    b'p' => self.joined = true,
                    b'd' if self.joined => {
                        assert!(h[3..3 + n].iter().all(|&x| x == b'A'));
                        self.count += n;
                    }
                    b'x' => self.closed = true,
                    _ => {}
                }
                pos += 3 + n;
            }
            self.pending.drain(..pos);
        }
    }
    pub fn fanout(v: usize) {
        let (mut gate, child) = UnixStream::pair().unwrap();
        let fd = child.as_raw_fd();
        let mut cmd = Command::new("/bin/sh");
        cmd.env_clear().env("PATH", "/bin:/usr/bin").args([
            "-c",
            "read x <&9 || exit 2; head -c 16777216 /dev/zero | tr '\\000' A",
        ]);
        // SAFETY: only async-signal-safe calls run after fork. Keep the start gate
        // off the PTY so even a run with zero viewers has the same producer.
        unsafe {
            cmd.pre_exec(move || {
                if libc::dup2(fd, 9) < 0 || libc::fcntl(9, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut s = Supervisor::spawn(cmd, 80, 24).unwrap();
        drop(child);
        let mut viewers: Vec<_> = (0..v)
            .map(|_| {
                let (socket, peer) = UnixStream::pair().unwrap();
                socket.set_nonblocking(true).unwrap();
                s.attach(peer).unwrap();
                Viewer {
                    socket,
                    pending: vec![],
                    joined: false,
                    count: 0,
                    closed: false,
                }
            })
            .collect();
        let t = Instant::now();
        while viewers.iter().any(|p| !p.joined) {
            assert!(t.elapsed().as_secs() < 10);
            assert!(s.tick(Duration::from_millis(5)).unwrap().is_none());
            for p in &mut viewers {
                p.drain()
            }
        }
        gate.write_all(b"go\n").unwrap();
        loop {
            assert!(t.elapsed().as_secs() < 300);
            let status = s.tick(Duration::from_millis(25)).unwrap();
            for p in &mut viewers {
                p.drain()
            }
            if let Some(status) = status {
                assert!(status.success());
                break;
            }
        }
        assert_eq!(s.output_bytes(), 16 * M as u64);
        assert_eq!(s.recoveries(), 0);
        for p in viewers {
            assert_eq!(p.count, 16 * M);
            assert!(p.closed && p.pending.is_empty());
        }
    }
}
fn main() {
    let mut args = std::env::args_os().skip(1);
    assert_eq!(args.next().unwrap(), "--out-dir");
    let dir = PathBuf::from(args.next().unwrap());
    assert!(args.next().is_none());
    fs::create_dir_all(&dir).unwrap();
    let create =
        |name: &str| File::create_new(dir.join(format!("Pomar-Delta-v2-{name}.csv"))).unwrap();
    let mut b = Bench {
        scale: create("Scaling"),
        life: create("Lifecycle"),
        start: Instant::now(),
        covered: 0,
    };
    let mut summary = create("Summary");
    let mut idle = create("Idle");
    writeln!(b.scale,"suite,arm,n_scale,param_label,samples,wall_ns,wall_ms,cpu_ms,p50_us,p99_us,max_us,rss_kib,bytes_processed,ops_per_sec,unit,alloc_calls,peak_heap_kib").unwrap();
    writeln!(b.life, "stage,start_ns,stage_ns,exit_code").unwrap();
    writeln!(idle,"suite,arm,window_ms,poll_wakeups,voluntary_switches,involuntary_switches,cpu_user_ms,cpu_sys_ms,rss_start_kib,rss_end_kib").unwrap();
    #[cfg(target_os = "linux")]
    let polls = linux::idle(&mut b, &mut idle).to_string();
    #[cfg(not(target_os = "linux"))]
    let polls = "";
    #[cfg(target_os = "macos")]
    darwin_idle(&mut b, &mut idle);
    portable(&mut b);
    #[cfg(target_os = "linux")]
    let pty = {
        let mut value = String::new();
        for v in [0, 1, 4, 8, 16] {
            let rate = b.run("guestd_fanout", "pty", v, 1, 16 * M, || linux::fanout(v));
            if v == 1 {
                value = format!("{rate:.6}");
            }
        }
        value
    };
    #[cfg(not(target_os = "linux"))]
    let pty = "";
    let ns = b.start.elapsed().as_nanos();
    writeln!(summary,"arm,pty_throughput_mib_s,paste_256k_ms,attach_grant_ms,detach_reconstruct_ms,double_fork_term_ms,double_fork_natural_ms,idle_500ms_polls,guestd_idle_rss_kib,total_ns,classified_ns,unclassified_ms").unwrap();
    writeln!(
        summary,
        "{}-{},{pty},,,,,,{polls},,{ns},{},{:.6}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        b.covered,
        (ns - b.covered) as f64 / 1e6
    )
    .unwrap();
}

// Host-only control. This measures the polling floor, never a Linux guest.
#[cfg(target_os = "macos")]
fn darwin_idle(b: &mut Bench, idle: &mut File) {
    use std::os::{fd::AsRawFd, unix::net::UnixStream};
    fn current_rss() -> u64 {
        // SAFETY: the libproc result is used only on a complete read for this process.
        unsafe {
            let mut info: libc::proc_taskinfo = std::mem::zeroed();
            let size = std::mem::size_of_val(&info) as i32;
            assert_eq!(
                libc::proc_pidinfo(
                    libc::getpid(),
                    libc::PROC_PIDTASKINFO,
                    0,
                    std::ptr::addr_of_mut!(info).cast(),
                    size
                ),
                size
            );
            info.pti_resident_size / 1024
        }
    }
    let (a, _peer) = UnixStream::pair().unwrap();
    for window in [500, 5000] {
        let mut fd = libc::pollfd {
            fd: a.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let from = current_rss();
        let u = usage();
        let t = Instant::now();
        let duration = std::time::Duration::from_millis(window);
        let mut ready = 0;
        while let Some(left) = duration.checked_sub(t.elapsed()) {
            // SAFETY: one live endpoint and a valid pollfd.
            let rc = unsafe { libc::poll(&mut fd, 1, left.as_nanos().div_ceil(1000000) as i32) };
            if rc < 0 {
                assert_eq!(
                    std::io::Error::last_os_error().kind(),
                    std::io::ErrorKind::Interrupted
                )
            } else {
                ready += rc
            }
        }
        let ns = t.elapsed().as_nanos();
        let z = usage();
        writeln!(
            idle,
            "socketpair_control,macos,{:.6},{ready},{},{},{:.6},{:.6},{from},{}",
            ns as f64 / 1e6,
            z.ru_nvcsw - u.ru_nvcsw,
            z.ru_nivcsw - u.ru_nivcsw,
            ms(z.ru_utime) - ms(u.ru_utime),
            ms(z.ru_stime) - ms(u.ru_stime),
            current_rss()
        )
        .unwrap();
        b.stage(&format!("socketpair_control_{window}"), t, ns);
    }
}

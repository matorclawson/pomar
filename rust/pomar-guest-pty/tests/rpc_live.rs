#![cfg(target_os = "linux")]

use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Helper(std::process::Child);
impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

// Run explicitly in an isolated Linux guest with the launcher's privileges:
// Build example rpc_test_helper first; set POMAR_RPC_TEST_HELPER_BIN to its path,
// and POMAR_RPC_TEST_SOCKET to a fresh socket path before invoking this ignored test.
// The socket path must be new and its parent owned by the test environment.
#[test]
#[ignore = "requires an isolated Linux guest with guest launcher privileges"]
fn rpc_exit_drains_ordered_output() {
    run_case(false, false);
    run_case(true, false);
    run_case(false, true);
    run_stop_case();
}

fn run_stop_case() {
    let socket = std::env::var_os("POMAR_RPC_TEST_SOCKET").expect("set a fresh test socket path");
    let mut helper = Helper(
        Command::new(std::env::var_os("POMAR_RPC_TEST_HELPER_BIN").expect("set helper binary"))
            .env("POMAR_RPC_TEST_STOP", "1")
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut client = loop {
        match UnixStream::connect(&socket) {
            Ok(c) => break c,
            Err(e) => {
                assert!(Instant::now() < deadline, "listener did not start: {e}");
                assert!(
                    helper.0.try_wait().unwrap().is_none(),
                    "helper exited early"
                );
                thread::sleep(Duration::from_millis(10));
            }
        }
    };
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut line = Vec::new();
    loop {
        let mut b = [0];
        client.read_exact(&mut b).unwrap();
        line.push(b[0]);
        assert!(line.len() <= 32);
        if b[0] == b'\n' {
            break;
        }
    }
    let pid: i32 = std::str::from_utf8(&line)
        .unwrap()
        .strip_prefix("PID:")
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(pid > 1);
    assert_eq!(
        unsafe { libc::kill(helper.0.id() as i32, libc::SIGTERM) },
        0
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = helper.0.try_wait().unwrap() {
            assert!(status.success(), "stop returned {status}");
            break;
        }
        assert!(Instant::now() < deadline, "stop did not complete");
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        unsafe { libc::kill(pid, 0) },
        -1,
        "descendant survived stop"
    );
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );
    std::fs::remove_file(socket).unwrap();
}

fn run_case(fail: bool, descendant: bool) {
    let socket = std::env::var_os("POMAR_RPC_TEST_SOCKET").expect("set a fresh test socket path");
    assert_eq!(unsafe { libc::geteuid() }, 0, "guest launcher needs root");
    let mut command =
        Command::new(std::env::var_os("POMAR_RPC_TEST_HELPER_BIN").expect("set helper binary"));
    if fail {
        command.env("POMAR_RPC_TEST_FAIL", "1");
    } else {
        command.env_remove("POMAR_RPC_TEST_FAIL");
    }
    if descendant {
        command.env("POMAR_RPC_TEST_DESCENDANT", "1");
    } else {
        command.env_remove("POMAR_RPC_TEST_DESCENDANT");
    }
    let mut helper = Helper(command.stdout(Stdio::null()).spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut client = loop {
        match UnixStream::connect(&socket) {
            Ok(c) => break c,
            Err(e) => {
                assert!(Instant::now() < deadline, "listener did not start: {e}");
                assert!(
                    helper.0.try_wait().unwrap().is_none(),
                    "helper exited early"
                );
                thread::sleep(Duration::from_millis(10));
            }
        }
    };
    client
        .set_read_timeout(Some(Duration::from_millis(150)))
        .unwrap();
    client.write_all(b"g").unwrap();
    thread::sleep(Duration::from_millis(20));
    client.write_all(b"o").unwrap();
    let mut premature = [0u8; 1];
    match client.read(&mut premature) {
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ) => {}
        other => panic!("output or disconnect before newline: {other:?}"),
    }
    client.write_all(b"\n").unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    thread::sleep(Duration::from_millis(250));
    let mut got = Vec::new();
    let drain_started = Instant::now();
    client.read_to_end(&mut got).unwrap();
    assert!(
        drain_started.elapsed() < Duration::from_secs(5),
        "relay did not close promptly"
    );
    let mut expected = b"READY".to_vec();
    expected.extend_from_slice(&vec![0; 32768]);
    expected.extend_from_slice(b"END");
    let descendant_pid = if descendant {
        assert!(
            got.starts_with(&expected),
            "relay lost or reordered child output"
        );
        let suffix = std::str::from_utf8(&got[expected.len()..]).unwrap();
        let pid: i32 = suffix
            .strip_prefix("PID:")
            .unwrap()
            .strip_suffix('\n')
            .unwrap()
            .parse()
            .unwrap();
        assert!(pid > 1);
        Some(pid)
    } else {
        assert_eq!(got, expected, "relay lost or reordered child output");
        None
    };
    assert_eq!(
        helper.0.wait().unwrap().success(),
        !fail,
        "helper exit status did not reflect vendor status"
    );
    if let Some(pid) = descendant_pid {
        // The helper is a subreaper; once it exits, its group cleanup should
        // have killed and reaped the socket-holding descendant.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "descendant still exists");
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
    }
    std::fs::remove_file(socket).unwrap();
}

// Separate test: a pidfd keeps cleanup bound to the worker even if its PID is reused.
#[test]
#[ignore = "requires an isolated Linux guest with guest launcher privileges"]
fn rpc_detached_descendant_on_exit() {
    detached_case(false);
}

#[test]
#[ignore = "requires an isolated Linux guest with guest launcher privileges"]
fn rpc_detached_descendant_on_stop() {
    detached_case(true);
}

struct WorkerFd(i32);
impl Drop for WorkerFd {
    fn drop(&mut self) {
        unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.0,
                libc::SIGKILL,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            );
            libc::close(self.0);
        }
    }
}

fn detached_case(stop: bool) {
    assert_eq!(unsafe { libc::geteuid() }, 0);
    let socket = std::env::var_os("POMAR_RPC_TEST_SOCKET").expect("fresh socket path");
    let mut command = Command::new(std::env::var_os("POMAR_RPC_TEST_HELPER_BIN").expect("helper"));
    command.env("POMAR_RPC_TEST_DETACHED", "1");
    if stop {
        command.env("POMAR_RPC_TEST_STOP", "1");
    } else {
        command.env_remove("POMAR_RPC_TEST_STOP");
    }
    let mut helper = Helper(command.stdout(Stdio::null()).spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut client = loop {
        match UnixStream::connect(&socket) {
            Ok(c) => break c,
            Err(e) => {
                assert!(Instant::now() < deadline, "listener did not start: {e}");
                assert!(
                    helper.0.try_wait().unwrap().is_none(),
                    "helper exited early"
                );
                thread::sleep(Duration::from_millis(10));
            }
        }
    };
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    client.write_all(b"go\n").unwrap();
    let mut line = Vec::new();
    loop {
        let mut byte = [0];
        client.read_exact(&mut byte).unwrap();
        line.push(byte[0]);
        assert!(line.len() <= 32);
        if byte[0] == b'\n' {
            break;
        }
    }
    let pid: i32 = std::str::from_utf8(&line)
        .unwrap()
        .strip_prefix("PID:")
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(pid > 1);
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as i32;
    assert!(fd >= 0, "pidfd_open: {}", std::io::Error::last_os_error());
    let worker = WorkerFd(fd);
    if stop {
        assert_eq!(
            unsafe { libc::kill(helper.0.id() as i32, libc::SIGTERM) },
            0
        );
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if helper.0.try_wait().unwrap().is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "helper did not exit");
        thread::sleep(Duration::from_millis(10));
    }
    let mut pollfd = libc::pollfd {
        fd: worker.0,
        events: libc::POLLIN,
        revents: 0,
    };
    let exited = unsafe { libc::poll(&mut pollfd, 1, 1000) };
    std::fs::remove_file(socket).unwrap();
    assert_eq!(exited, 1, "detached worker survived helper exit");
    assert_ne!(pollfd.revents & libc::POLLIN, 0, "worker did not exit");
}

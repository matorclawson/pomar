#![cfg(target_os = "linux")]

use std::{
    io::{Read, Write},
    os::unix::net::{UnixListener, UnixStream},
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
// POMAR_RPC_TEST_SOCKET=/private/test/rpc.sock cargo test -p pomar-guest-pty --test rpc_live -- --ignored --test-threads=1
// The socket path must be new and its parent owned by the test environment.
#[test]
#[ignore = "requires an isolated Linux guest with guest launcher privileges"]
fn rpc_exit_drains_ordered_output() {
    let socket = std::env::var_os("POMAR_RPC_TEST_SOCKET").expect("set a fresh test socket path");
    if std::env::var_os("POMAR_RPC_TEST_HELPER").is_some() {
        let listener = UnixListener::bind(&socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        let signals = pomar_guest_pty::Signals::install().unwrap();
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "read line; head -c 32768 /dev/zero; printf END"]);
        pomar_guest_pty::rpc::serve(cmd, listener, &signals).unwrap();
        return;
    }
    assert_eq!(unsafe { libc::geteuid() }, 0, "guest launcher needs root");
    let mut helper = Helper(
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "rpc_exit_drains_ordered_output",
                "--nocapture",
            ])
            .env("POMAR_RPC_TEST_HELPER", "1")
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
    for byte in b"go\n" {
        client.write_all(&[*byte]).unwrap();
    }
    thread::sleep(Duration::from_millis(250));
    let mut got = Vec::new();
    client.read_to_end(&mut got).unwrap();
    let mut expected = vec![0; 32768];
    expected.extend_from_slice(b"END");
    assert_eq!(got, expected, "relay lost or reordered child output");
    assert!(helper.0.wait().unwrap().success());
    std::fs::remove_file(socket).unwrap();
}

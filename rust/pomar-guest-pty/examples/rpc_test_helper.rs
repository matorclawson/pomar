//! Standalone helper for the explicitly invoked Linux RPC integration test.

#[cfg(target_os = "linux")]
use std::{os::unix::net::UnixListener, process::Command};

#[cfg(target_os = "linux")]
fn main() -> std::io::Result<()> {
    let socket = std::env::var_os("POMAR_RPC_TEST_SOCKET")
        .ok_or_else(|| std::io::Error::other("missing POMAR_RPC_TEST_SOCKET"))?;
    let signals = pomar_guest_pty::Signals::install()?;
    let listener = UnixListener::bind(socket)?;
    listener.set_nonblocking(true)?;
    let mut cmd = Command::new("/bin/sh");
    let status = if std::env::var_os("POMAR_RPC_TEST_FAIL").is_some() {
        "17"
    } else {
        "0"
    };
    let descendant = if std::env::var_os("POMAR_RPC_TEST_DESCENDANT").is_some() {
        "hold"
    } else {
        "none"
    };
    let script = if std::env::var_os("POMAR_RPC_TEST_STOP").is_some() {
        r#"sleep 30 & printf 'PID:%s\n' "$!"; wait"#
    } else {
        r#"first=$(head -c 1); test "$first" = g || exit 2; printf READY; IFS= read -r rest; test "$rest" = o || exit 3; head -c 32768 /dev/zero; printf END; if test "$2" = hold; then sleep 30 & printf 'PID:%s\n' "$!"; fi; if test "$1" = 17; then exec 0<&- 1>&-; sleep 1; fi; exit "$1""#
    };
    cmd.args(["-c", script, "rpc-test", status, descendant]);
    pomar_guest_pty::rpc::serve(cmd, listener, &signals)
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("rpc_test_helper requires Linux");
    std::process::exit(1);
}

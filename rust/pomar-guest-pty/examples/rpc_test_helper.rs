//! Standalone helper for the explicitly invoked Linux RPC integration test.

#[cfg(target_os = "linux")]
use std::{
    io::{Read, Write},
    os::unix::{net::UnixListener, process::CommandExt},
    process::Command,
    time::Duration,
};

#[cfg(target_os = "linux")]
fn main() -> std::io::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("detached-worker") {
        std::thread::sleep(Duration::from_secs(30));
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("detached-leader") {
        let mut start = [0];
        std::io::stdin().read_exact(&mut start)?;
        let mut worker = Command::new(std::env::current_exe()?);
        worker.arg("detached-worker");
        // The test worker leaves the leader's session before exec.
        unsafe {
            worker.pre_exec(|| {
                if libc::setsid() < 0 {
                    Err(std::io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
        let child = worker.spawn()?;
        println!("PID:{}", child.id());
        std::io::stdout().flush()?;
        if std::env::var_os("POMAR_RPC_TEST_STOP").is_some() {
            std::thread::sleep(Duration::from_secs(30));
        }
        return Ok(());
    }
    let socket = std::env::var_os("POMAR_RPC_TEST_SOCKET")
        .ok_or_else(|| std::io::Error::other("missing POMAR_RPC_TEST_SOCKET"))?;
    let signals = pomar_guest_pty::Signals::install()?;
    let listener = UnixListener::bind(socket)?;
    listener.set_nonblocking(true)?;
    if std::env::var_os("POMAR_RPC_TEST_DETACHED").is_some() {
        let mut cmd = Command::new(std::env::current_exe()?);
        cmd.arg("detached-leader");
        return pomar_guest_pty::rpc::serve(cmd, listener, &signals);
    }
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

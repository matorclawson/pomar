//! Launch with a dedicated, trusted listening Unix socket already on fd 3.
#[cfg(target_os = "linux")]
fn main() -> std::io::Result<()> {
    use std::{
        io,
        os::{
            fd::FromRawFd,
            unix::net::{UnixListener, UnixStream},
        },
        process::Command,
    };
    let mut args = std::env::args_os().skip(1).peekable();
    if args.next_if(|a| a == "-artifact-export").is_some() {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let invalid = || io::Error::other("invalid protected export");
        let name = args
            .next()
            .and_then(|v| v.into_string().ok())
            .ok_or_else(invalid)?;
        if args.next_if(|a| a == "-artifact-max").is_none() {
            return Err(invalid());
        }
        let max = args
            .next()
            .and_then(|v| v.into_string().ok()?.parse().ok())
            .ok_or_else(invalid)?;
        if args.next_if(|a| a == "-artifact-timeout-s").is_none() {
            return Err(invalid());
        }
        let secs = args
            .next()
            .and_then(|v| v.into_string().ok()?.parse::<u32>().ok())
            .ok_or_else(invalid)?;
        if args.next().is_some() || !(1..=600).contains(&secs) || unsafe { libc::geteuid() } != 0 {
            return Err(invalid());
        }
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(secs.into()));
            std::process::exit(124)
        });
        let path = "/pomar/outputs/.pomar-stage";
        let before = std::fs::symlink_metadata(path)?;
        let dir = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(path)?;
        let after = dir.metadata()?;
        if !before.is_dir() || before.dev() != after.dev() || before.ino() != after.ino() {
            return Err(invalid());
        }
        return pomar_guest_pty::artifact::export(&dir, &name, max, 1000, &mut io::stdout().lock());
    }
    if args.next_if(|a| a == "--export").is_some() {
        if unsafe { libc::geteuid() } != 1000 {
            return Err(io::Error::other("local export requires uid 1000"));
        }
        let root = args
            .next()
            .ok_or_else(|| io::Error::other("missing root"))?;
        let name = args
            .next()
            .and_then(|v| v.into_string().ok())
            .ok_or_else(|| io::Error::other("missing name"))?;
        let max = args
            .next()
            .and_then(|v| v.into_string().ok()?.parse().ok())
            .ok_or_else(|| io::Error::other("missing maximum"))?;
        if args.next().is_some() {
            return Err(io::Error::other("unexpected argument"));
        }
        return pomar_guest_pty::artifact::export(
            &std::fs::File::open(root)?,
            &name,
            max,
            1000,
            &mut io::stdout().lock(),
        );
    }
    use pomar_guest_pty::proxy::{Route, DEFAULTS};
    let mut routes = vec![];
    let mut cwd = None;
    let mut env = std::collections::BTreeMap::new();
    let mut rpc = false;
    let mut auth = false;
    let mut connected = false;
    let mut seat = None;
    loop {
        let bad = || io::Error::other("invalid guest launch option");
        if args.next_if(|a| a == "--").is_some() {
            break;
        }
        if args.next_if(|a| a == "--rpc").is_some() {
            rpc = true;
            continue;
        }
        if args.next_if(|a| a == "--auth").is_some() {
            auth = true;
            continue;
        }
        if args.next_if(|a| a == "--proxies").is_some() {
            for spec in DEFAULTS {
                routes.push(Route::parse(spec)?)
            }
        } else if args.next_if(|a| a == "--proxy").is_some() {
            let spec = args
                .next()
                .and_then(|v| v.into_string().ok())
                .ok_or_else(bad)?;
            routes.push(Route::parse(&spec)?);
        } else if args.next_if(|a| a == "--cwd").is_some() {
            let dir = std::path::PathBuf::from(args.next().ok_or_else(bad)?);
            if !dir.is_absolute() || cwd.replace(dir).is_some() {
                return Err(bad());
            }
        } else if args.next_if(|a| a == "--env").is_some() {
            let spec = args
                .next()
                .and_then(|v| v.into_string().ok())
                .ok_or_else(bad)?;
            let (k, v) = spec.split_once('=').ok_or_else(bad)?;
            if k.is_empty()
                || !k.bytes().enumerate().all(|(i, c)| {
                    c == b'_' || c.is_ascii_alphabetic() || i > 0 && c.is_ascii_digit()
                })
            {
                return Err(io::Error::other("invalid environment name"));
            }
            env.insert(k.to_owned(), v.to_owned());
        } else if args.next_if(|a| a == "--connected").is_some() {
            if connected {
                return Err(bad());
            }
            connected = true;
        } else if args.next_if(|a| a == "--seat").is_some() {
            if seat.is_some() {
                return Err(bad());
            }
            let mut next = || {
                args.next()
                    .and_then(|a| a.into_string().ok())
                    .unwrap_or_default()
            };
            seat = Some(pomar_guest_pty::Seat::new(&next(), &next(), &next())?);
        } else if args
            .peek()
            .is_some_and(|a| a.as_encoded_bytes().starts_with(b"-"))
        {
            return Err(bad());
        } else {
            break;
        }
    }
    if !connected && seat.is_none() {
        return Err(io::Error::other(
            "listener requires --seat ENV SESSION INCARNATION",
        ));
    }
    let program = args.next().ok_or_else(|| {
        io::Error::other("usage: pomar-guestd [--proxies] [--proxy SPEC] [--cwd PATH] [--env K=V] [--connected] [--seat ENV SESSION INCARNATION] [--] PROGRAM [ARG...] (listener on fd 3)")
    })?;
    // SAFETY: fd 3 belongs to the launcher contract. Check it before
    // taking ownership. Never leak the listener to the unprivileged child.
    let (listener, stream) = unsafe {
        if libc::fcntl(3, libc::F_SETFD, libc::FD_CLOEXEC) < 0 {
            return Err(io::Error::last_os_error());
        }
        if connected {
            (None, Some(UnixStream::from_raw_fd(3)))
        } else {
            (Some(UnixListener::from_raw_fd(3)), None)
        }
    };
    if let Some(l) = &listener {
        l.local_addr()?;
        l.set_nonblocking(true)?;
    }
    let mut cmd = Command::new(program);
    cmd.args(args)
        .env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .envs(env);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let signals = pomar_guest_pty::Signals::install()?;
    for route in &routes {
        let url = format!("http://{}", route.addr());
        match route.port() {
            7070 => {
                cmd.env("GOPROXY", &url);
            }
            7071 => {
                cmd.env("npm_config_registry", format!("{url}/"));
            }
            7072 => {
                cmd.env("HTTPS_PROXY", &url)
                    .env("HTTP_PROXY", &url)
                    .env("ALL_PROXY", &url)
                    .env("NO_PROXY", "127.0.0.1,localhost")
                    .env("no_proxy", "127.0.0.1,localhost");
            }
            _ => {}
        }
    }
    if auth {
        let raw = std::fs::read("/run/pomar-cred/env")?;
        for e in raw.split(|b| *b == 0).filter(|e| !e.is_empty()) {
            let (k, v) = std::str::from_utf8(e)
                .map_err(|_| io::Error::other("auth encoding"))?
                .split_once('=')
                .ok_or_else(|| io::Error::other("auth encoding"))?;
            if !matches!(
                k,
                "OPENAI_API_KEY"
                    | "ANTHROPIC_API_KEY"
                    | "CLAUDE_CODE_OAUTH_TOKEN"
                    | "GEMINI_API_KEY"
                    | "GOOGLE_API_KEY"
                    | "AGY_ADC_AUTH"
            ) {
                return Err(io::Error::other("auth key"));
            }
            cmd.env(k, v);
        }
    }
    let ready = pomar_guest_pty::proxy::start(routes)?;
    if rpc {
        return pomar_guest_pty::rpc::serve(
            cmd,
            listener.ok_or_else(|| io::Error::other("rpc listener"))?,
            &signals,
        );
    }
    let mut owner = pomar_guest_pty::Supervisor::spawn(cmd, 80, 24)?;
    if let Some(seat) = seat {
        owner.bind_seat(seat)?
    }
    if let Some(s) = stream {
        s.peer_addr()?;
        owner.attach(s)?;
    }
    let status = owner.serve(listener.as_ref(), &signals)?;
    drop(owner);
    drop(ready);
    std::process::exit(status.code().unwrap_or(1));
}
#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("pomar-guestd requires Linux");
    std::process::exit(2)
}

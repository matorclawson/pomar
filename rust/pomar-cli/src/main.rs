mod integrate;
mod cdp;
mod shares;
mod manifest;
mod vendor;
mod boot;
mod ci;
mod control;
mod images;
mod live;
mod mcp;
mod owner;
mod persistent;
mod proxy;
mod recovery;
mod rpc_call;
mod seat;
mod trial;
mod vault;
mod venue;
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::{Duration, Instant},
};
type Result<T = ()> = io::Result<T>;
fn ensure(ok: bool, msg: &'static str) -> Result {
    if ok {
        Ok(())
    } else {
        Err(io::Error::other(msg))
    }
}
fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| io::Error::other("missing configuration field"))
}
fn read(p: &Path) -> Result<Value> {
    let f = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(p)?;
    let m = f.metadata()?;
    ensure(
        m.is_file() && m.len() <= 65536 && m.uid() == pomar_local::effective_uid(),
        "invalid metadata file",
    )?;
    serde_json::from_reader(f.take(65537)).map_err(|_| io::Error::other("invalid JSON"))
}
fn save(p: &Path, v: &Value) -> Result {
    let mut f = File::options()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(p)?;
    serde_json::to_writer(&mut f, v)?;
    f.sync_all()
}
fn harness(s: &str) -> bool {
    matches!(s, "claude" | "codex" | "agy")
}
fn valid(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}
fn distribution() -> Value {
    json!({"version":"slice19","guest_sha256":"32ee78bb5de2517600001bb327760b8e0ca94d10389b83c1d3e4585407cb64b2","virtualization_entitlement":"com.apple.security.virtualization","thin_cow_accounting":true,"signing_modes":["unsigned","local","developer-id"],"distribution_channels":["kit","homebrew"]})
}
fn contracts() -> Value {
    json!({"schema":"pomar-contracts/v1","distribution":distribution(),"disk":{"scope":"seats_and_ci","fields":["physical_disk_bytes","logical_disk_bytes","headroom_bytes"],"active_headroom":venue::ACTIVE_DISK_HEADROOM,"ci_export":venue::CI_EXPORT},"lifecycle":{"stop":"ends_guest","snapshot":{"supported":false,"pause":false,"save":false,"restore":false,"prewarmed":false,"cold_start_target_ms_lt":200,"resume_target_ms_lt":200,"measured":false}}})
}
#[test]
fn release_contract() {
    let d = distribution();
    assert_eq!(
        d["guest_sha256"],
        format!(
            "{:x}",
            <sha2::Sha256 as sha2::Digest>::digest(include_bytes!(
                "../../../artifacts/pomar-guestd-aarch64"
            ))
        )
    );
    assert_eq!(contracts()["lifecycle"]["snapshot"]["supported"], false);
}
fn dispatch() -> Result {
    let a: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = a.iter().map(String::as_str).collect();
    if control::cli(&args)? { return Ok(()); }
    if let ["session", "rpc-call", name, flags @ ..] = args.as_slice() {
        return rpc_call::run(name, flags);
    }
    if let ["seat", op, "-actor", "rust-seat", ..] = args.as_slice() {
        if !matches!(*op, "seal" | "check-root") && std::env::var_os("POMAR_VENUE").is_some() {
            ensure(!persistent::open()?.rpc_only(), "RPC-only venue refuses interactive trials")?;
        }
    }
    match args.as_slice() {
        [op @ ("plan" | "apply"), rest @ ..] => manifest::command(*op == "apply",rest)?,
        ["harness", rest @ ..] => vendor::command(rest)?,
        ["integrate", rest @ ..] => integrate::command(rest)?,
        ["acp-bridge", rest @ ..] => control::acp::command(rest)?,
        ["mcp"] => mcp::serve()?,
        [] | ["help"] | ["--help"] => println!("{}", include_str!("usage.txt")),
        ["version"] | ["--version"] => println!("pomar {} slice19", env!("CARGO_PKG_VERSION")),
        ["help", "-json"] => println!(
            "{}",
            json!({"distribution":distribution(),"contracts":contracts(),"rpc_only":{"init":"--rpc-only","default":false,"mode":"rpc","tool":"pomar_rpc_call","timeout_ms":[1,120000],"max_line_bytes":262144},"actor":"rust-seat","commands":["check-root","seal","trial","live","status","probe","attach","stop","receipt"],"ci":["run","jobs","logs","wait","attempt start|list|get|progress|wait|stop|recover|rm|log|pins|artifact-set|output|result|signing-key","result verify"],"headless":["mcp","cred put|ls|rm","session state|rpc|rpc-call","seat rotate-cred|switch|diff|rm"],"persistent":["seats","seat profile","seat up","seat status","seat attach","seat stop","seat recover NAME --incarnation INC","session ls|show|screen|scrollback|health|send|paste|stop|attach"],"turn_reply":{"method":"turn.reply","expect_seq":"optional exact match","max_frames":16,"max_line_bytes":rpc_call::MAX_LINE,"max_input_bytes":1048576},"integrate":{"targets":["openclaw","hermes","nanoclaw"],"required":["--seat","--venue"],"nanoclaw_required":["--state-dir"],"optional":["--agent","--cred","--pomar-bin","--out"]},"acp_bridge":{"agents":control::acp::AGENTS,"transport":"stdio","work_policy":"verify-clean","max_line_bytes":rpc_call::MAX_LINE,"rpc_only":true},"control":["acp-bridge","serve","daemon status|stop","turn start|reply|stream|wait|status|list|cancel","turn incident ID --venue-id ID --seat NAME --incarnation INC","turn incidents --venue-id ID [--limit N] [--after CURSOR]","events","seat wake|park|hibernate"],"harness":["sync","resolve","fetch","verify","profile"],"manifest":{"schema":"pomar.manifest/v1","tiers":["airgapped","restricted","balanced"]},"host_commands":["plan -f FILE [--json]","apply -f FILE [--json]","verify host","venue init","venue status","venue classify","venue identify","volume create","volume rm","status","doctor","health","attempt capacity","image check","image load","base build"],"protocol":"pomar-terminal/v2"})
        ),
        ["seat", op, "-actor", "rust-seat", rest @ ..] => match (*op, rest) {
            ("check-root", ["--scratch-root", d]) => owner::empty(Path::new(d))?,
            ("seal", ["--config", file]) => println!("{}", owner::seal(read(Path::new(file))?)?),
            ("live", ["--scratch-root", d, args @ ..]) => {
                let (profiles, full) = live::parse(args)?;
                live::run(Path::new(d), &profiles, full)?
            }
            ("trial", ["--config", file, "--scratch-root", d, flags @ ..]) => {
                ensure(
                    matches!(
                        flags,
                        [] | ["--keep-failed-scratch"]
                            | ["--verify-full-digest"]
                            | ["--keep-failed-scratch", "--verify-full-digest"]
                    ),
                    "invalid trial flags",
                )?;
                owner::run(
                    Path::new(d),
                    read(Path::new(file))?,
                    flags.contains(&"--keep-failed-scratch"),
                    flags.contains(&"--verify-full-digest"),
                )?
            }
            (_, ["-trial-dir", d, "-incarnation", i]) => trial::action(op, Path::new(d), i, false)?,
            ("attach", ["-view", "-trial-dir", d, "-incarnation", i])
            | ("attach", ["-trial-dir", d, "-incarnation", i, "-view"]) => {
                trial::action(op, Path::new(d), i, true)?
            }
            _ => return Err(io::Error::other("invalid seat arguments, see pomar help")),
        },
        ["seats" | "seat" | "session" | "__seat-owner", ..] => persistent::command(&args)?,
        ["cred", rest @ ..] => vault::command(rest)?,
        ["attempt", "capacity", ..] => venue::command(&args)?,
        ["verify", "host", rest @ ..] => ci::host::run(rest)?,
        ["run" | "jobs" | "logs" | "wait" | "attempt" | "result" | "__ci", ..] => {
            ci::command(&args)?
        }
        _ => venue::command(&args)?,
    };
    Ok(())
}
fn main() {
    unsafe {
        libc::umask(0o077);
    }
    if let Err(e) = dispatch() {
        eprintln!("pomar: {e}");
        std::process::exit(1)
    }
}

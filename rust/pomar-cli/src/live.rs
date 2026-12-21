use super::*;
use std::{
    env,
    io::IsTerminal,
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
    thread,
};
fn checkpoint(d: &Path, v: &Value) -> Result {
    let p = d.join(".next");
    save(&p, v)?;
    fs::rename(p, d.join("STATUS.json"))
}
fn wait_ready(child: &mut Child, d: &Path, vendor: &str) -> Result<String> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(300) && !owner::stopping() {
        ensure(child.try_wait()?.is_none(), "owner exited before readiness")?;
        if d.join("rust-trial.json").exists() {
            let id = read(&d.join("rust-trial.json"))?;
            let i = field(&id, "incarnation")?;
            ensure(valid(i) && id["agent"] == vendor, "trial identity mismatch")?;
            if trial::state(d, i, "running").is_ok() {
                return Ok(i.to_owned());
            }
        }
        thread::sleep(Duration::from_millis(200))
    }
    Err(io::Error::other("readiness timed out or cancelled"))
}
fn shutdown(child: &mut Child, d: &Path) -> Result {
    if child.try_wait()?.is_none() {
        let _ = File::create_new(d.join("stop"));
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(120) {
        if let Some(s) = child.try_wait()? {
            return ensure(s.success(), "owner failed, inspect private VM status");
        }
        thread::sleep(Duration::from_millis(100))
    }
    Err(io::Error::other(
        "stop uncertain, preserve private VM state",
    ))
}
fn one(
    root: &Path,
    vendor: &str,
    config: &str,
    full: bool,
    first: bool,
    status: &mut Value,
) -> Result {
    let d = root.join(vendor);
    owner::mkdir(&d)?;
    status[vendor] = json!({"stage":"boot","passed":false});
    checkpoint(root, status)?;
    let mut child = Command::new(env::current_exe()?)
        .args([
            "seat",
            "trial",
            "-actor",
            "rust-seat",
            "--config",
            config,
            "--scratch-root",
        ])
        .arg(&d)
        .args(full.then_some("--verify-full-digest"))
        .process_group(0)
        .stdin(Stdio::null())
        .spawn()?;
    let attempt = (|| -> Result<String> {
        let i = wait_ready(&mut child, &d, vendor)?;
        boot::record(root, &d, vendor, &i, first)?;
        let mut rejoined = false;
        for (phase,tip) in [
            ("probe","Checking idle controller, resize and five-second rejoin."),
            ("view","VIEW-ONLY • Keys are ignored. Ctrl-] detaches and starts controller attach."),
            ("controller","Complete an approved trial login and task. Detach with Ctrl-] for a manual rejoin, or exit the harness normally."),
            ("rejoin","Verify continuity, resize the window and detach or exit normally."),
        ] {
            ensure(!owner::stopping(),"trial cancelled")?;
            status[vendor]["stage"]=json!(phase);
            checkpoint(root,status)?;
            println!("{vendor} • {tip}");
            if phase=="probe" {
                trial::action("probe",&d,&i,false)?;
                continue;
            }
            if phase=="rejoin"{thread::sleep(Duration::from_secs(5))}
            let mut cmd=Command::new(env::current_exe()?);
            cmd.args(["seat","attach","-actor","rust-seat","-trial-dir"]).arg(&d).args(["-incarnation",&i]);
            if phase=="view"{cmd.arg("-view");}
            ensure(cmd.status()?.success(),"attach failed")?;
            rejoined=phase=="rejoin";
            let close=d.join("remote-close.json");
            if close.try_exists()? {
                ensure(phase!="view" && read(&close)?==read(&d.join("rust-trial.json"))?, "unexpected relay close")?;
                // Let the guest finish on its own. Do not turn a lost relay into a requested stop.
                status[vendor]["stage"]=json!("verify-exit");
                checkpoint(root,status)?;
                let start=Instant::now();
                while child.try_wait()?.is_none(){
                    ensure(!owner::stopping() && start.elapsed()<Duration::from_secs(90),"unconfirmed harness exit")?;
                    thread::sleep(Duration::from_millis(100));
                }
                ensure(child.wait()?.success() && read(&d.join("metrics/trial.json"))?["natural"]==true,"harness exit unverified")?;
                trial::receipt(&d,&i)?;
                status[vendor]["natural_exit"]=json!(true);
                break;
            }
        }
        status[vendor]["manual_rejoin"] = json!(rejoined);
        if rejoined {
            println!(
                "Did login, task, read-only viewing, resize and rejoin pass? Type yes to confirm."
            );
        } else {
            println!("Clean harness exit. Only the automated probe tested rejoin. Did login, task and read-only viewing pass? Type yes to confirm.");
        }
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        ensure(
            line.trim() == "yes" && !owner::stopping(),
            "operator did not confirm",
        )?;
        status[vendor]["operator_confirmed"] = json!(true);
        status[vendor]["stage"] = json!("teardown");
        checkpoint(root, status)?;
        Ok(i)
    })();
    let stopped = shutdown(&mut child, &d);
    status[vendor]["owner_success"] = json!(stopped.is_ok());
    stopped?;
    let inc = attempt?;
    for name in [
        "store",
        "tmp",
        "goproxy-cache",
        "work.img",
        "go.sock",
        "egress.sock",
        "agent.sock",
    ] {
        ensure(
            matches!(d.join(name).symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound),
            "incomplete cleanup",
        )?;
    }
    let row = trial::receipt(&d, &inc)?;
    let mut f = File::create_new(root.join(format!("Pomar-Delta-v2-{vendor}.csv")))?;
    writeln!(f, "{}\n{row}", trial::HEADER)?;
    f.sync_all()?;
    status[vendor]["stage"] = json!("complete");
    status[vendor]["passed"] = json!(true);
    checkpoint(root, status)
}
type Profiles<'a> = Vec<(&'a str, &'a str)>;
pub fn parse<'a>(mut args: &[&'a str]) -> Result<(Profiles<'a>, bool)> {
    let mut profiles = Vec::new();
    let mut full = false;
    while let Some((&flag, rest)) = args.split_first() {
        if flag == "--verify-full-digest" && !full {
            full = true;
            args = rest;
            continue;
        }
        let vendor = flag.strip_prefix("--").unwrap_or_default();
        ensure(
            harness(vendor) && !profiles.iter().any(|(k, _)| *k == vendor),
            "unknown or repeated live option",
        )?;
        let (&path, tail) = rest
            .split_first()
            .ok_or_else(|| io::Error::other("missing live profile"))?;
        ensure(
            !path.is_empty() && !path.starts_with('-'),
            "invalid live profile path",
        )?;
        profiles.push((vendor, path));
        args = tail;
    }
    ensure(!profiles.is_empty(), "provide at least one harness profile")?;
    Ok((profiles, full))
}
pub fn run(d: &Path, profiles: &[(&str, &str)], full: bool) -> Result {
    ensure(
        io::stdin().is_terminal() && io::stdout().is_terminal() && io::stderr().is_terminal(),
        "private TTY required",
    )?;
    owner::signals();
    owner::empty(d)?;
    let mut status = json!({"schema":"Pomar-Slice7","passed":false});
    for &(v, p) in profiles {
        let mut profile = read(Path::new(p))?;
        ensure(profile["agent"] == v, "profile harness mismatch")?;
        if let Some(fields) = profile.as_object_mut() {
            fields.remove("baseSealSHA256");
        }
        owner::validate_profile(&profile)?;
        venue::sockets(&d.join(v), false)?;
        venue::clone_volume(&owner::input(Path::new(field(&profile, "base")?))?, d)?;
        status[v] = json!({"stage":"pending","passed":false});
    }
    checkpoint(d, &status)?;
    for (index, &(v, p)) in profiles.iter().enumerate() {
        ensure(
            !owner::stopping() && read(Path::new(p))?["agent"] == v,
            "unexpected harness or cancellation",
        )?;
        let result = one(d, v, p, full, index == 0, &mut status);
        checkpoint(d, &status)?;
        result?;
    }
    status["passed"] = json!(true);
    checkpoint(d, &status)
}

#[test]
fn live_vendor_selection() {
    for mask in 1..8 {
        let mut args = vec![];
        for (n, flag) in ["--agy", "--codex", "--claude"].iter().enumerate() {
            if mask & (1 << n) != 0 {
                args.extend([*flag, "profile"]);
            }
        }
        let (jobs, full) = parse(&args).unwrap();
        assert_eq!(jobs.len() * 2, args.len());
        assert_eq!(jobs[0].0, &args[0][2..]);
        assert!(!full);
    }
    assert_eq!(
        parse(&["--agy", "a", "--verify-full-digest"]).unwrap(),
        (vec![("agy", "a")], true)
    );
    for args in [
        vec![],
        vec!["--agy"],
        vec!["--agy", "--codex"],
        vec!["--agy", "a", "--agy", "b"],
        vec!["--other", "x"],
        vec!["--verify-full-digest"],
    ] {
        assert!(parse(&args).is_err());
    }
}

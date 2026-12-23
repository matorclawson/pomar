//! Offline config generation. No daemon, shell expansion or credential lookup.
use super::*;
use std::{collections::BTreeMap, env};

fn absolute(s: &str) -> Result<&Path> {
    let p = Path::new(s);
    ensure(
        p.is_absolute() && !s.chars().any(char::is_control) && !s.contains('\\'),
        "expected absolute path",
    )?;
    Ok(p)
}

fn publish(path: &Path, text: &str) -> Result {
    let path = env::current_dir()?.join(path);
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing output parent"))?;
    owner::private(parent)?;
    let tmp = parent.join(persistent::random("integrate")?);
    let mut f = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    // link publishes the complete file without replacing even a dangling symlink.
    let result = (|| {
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        fs::hard_link(&tmp, &path)
    })();
    let cleanup = fs::remove_file(tmp);
    result.and(cleanup)
}

fn render(target: &str, args: &[&str]) -> Result<(String, Option<std::path::PathBuf>)> {
    let nano = target == "nanoclaw";
    ensure(
        nano || matches!(target, "openclaw" | "hermes"),
        "unknown integration",
    )?;
    let mut flags = BTreeMap::new();
    for pair in args.chunks(2) {
        let [k, v] = pair else {
            return Err(io::Error::other("missing value"));
        };
        ensure(
            matches!(*k, "--seat" | "--venue" | "--cred" | "--out")
                || if nano {
                    matches!(*k, "--state-dir" | "--agent")
                } else {
                    *k == "--pomar-bin"
                },
            "unsupported integration flag",
        )?;
        ensure(
            !v.is_empty() && flags.insert(*k, *v).is_none(),
            "duplicate or empty option",
        )?;
    }
    let required = |k| {
        flags
            .get(k)
            .copied()
            .ok_or_else(|| io::Error::other("missing integration option"))
    };
    let out = flags
        .get("--out")
        .map(|p| env::current_dir().map(|d| d.join(p)))
        .transpose()?;
    let seat = required("--seat")?;
    persistent::name(seat)?;
    let root = absolute(required("--venue")?)?;
    owner::private(root)?;
    venue::ci_sockets(root)?;
    persistent::preflight(&root.join("retained").join(seat))?;
    ensure(
        root.join("pomar.sock").as_os_str().len() < 104,
        "socket path too long",
    )?;
    let cred = flags.get("--cred").copied();
    ensure(cred.is_none_or(valid), "invalid credential ID")?;
    if nano {
        let agent = flags.get("--agent").copied().unwrap_or("agy");
        ensure(harness(agent), "unknown agent")?;
        let state = absolute(required("--state-dir")?)?;
        shares::group_state(state, root)?;
        let text = format!(
            include_str!("../../../integrations/nanoclaw/add-pomar/pomar.yaml.in"),
            venue = json!(root),
            state = json!(state),
            seat = json!(seat),
            agent = agent,
            credential = cred
                .map(|c| format!("\n    credential: {}", json!(c)))
                .unwrap_or_default()
        );
        manifest::parsed(&text)?;
        if let Some(path) = &out {
            ensure(
                !owner::overlap(path, state),
                "keep config outside group state",
            )?;
        }
        return Ok((text, out));
    }
    let bin = match flags.get("--pomar-bin") {
        Some(s) => absolute(s)?.to_owned(),
        None => env::current_exe()?.canonicalize()?,
    };
    let command = bin
        .to_str()
        .ok_or_else(|| io::Error::other("invalid executable path"))?;
    absolute(command)?;
    let mut argv = vec![
        "acp-bridge",
        "--seat",
        seat,
        "--venue",
        required("--venue")?,
        "--auto-wake",
    ];
    if let Some(c) = cred {
        argv.extend(["--cred", c]);
    }
    argv.push("--park-on-exit");
    let config = if target == "openclaw" {
        argv.insert(0, command);
        json!({"agents":{"pomar":{"argv":argv}}})
    } else {
        json!({"acp_command":command,"acp_args":argv,"select_model":false})
    };
    Ok((serde_json::to_string_pretty(&config)? + "\n", out))
}

pub(super) fn command(args: &[&str]) -> Result {
    let Some((target, args)) = args.split_first() else {
        return Err(io::Error::other("integration target required"));
    };
    let (text, out) = render(target, args)?;
    if let Some(path) = out {
        publish(&path, &text)
    } else {
        io::stdout().lock().write_all(text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Result<Self> {
            let mut base = env::temp_dir().canonicalize()?;
            if persistent::preflight(&base.join("p-0123456789abcdef/v/retained/demo")).is_err() {
                base = Path::new("/tmp").canonicalize()?;
            }
            let p = base.join(persistent::random("p")?);
            owner::mkdir(&p)?;
            Ok(Self(p))
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn acp_descriptors() -> Result {
        let v = Fixture::new()?;
        let path = v.0.to_str().unwrap();
        let bin = "/opt/Kit \"A\"/pomar";
        let args = [
            "--seat",
            "demo",
            "--venue",
            path,
            "--cred",
            "worker",
            "--pomar-bin",
            bin,
        ];
        let open: Value = serde_json::from_str(&render("openclaw", &args)?.0)?;
        let hermes: Value = serde_json::from_str(&render("hermes", &args)?.0)?;
        let a = &open["agents"]["pomar"]["argv"];
        assert_eq!(a[0], bin);
        assert_eq!(
            hermes,
            json!({"acp_command":bin,"acp_args":&a.as_array().unwrap()[1..],"select_model":false})
        );
        assert_eq!(
            hermes["acp_args"],
            json!([
                "acp-bridge",
                "--seat",
                "demo",
                "--venue",
                path,
                "--auto-wake",
                "--cred",
                "worker",
                "--park-on-exit"
            ])
        );
        Ok(())
    }
    #[test]
    fn group_manifest() -> Result {
        let v = Fixture::new()?;
        let state = v.0.join("group # \"a\"");
        let root = v.0.join("v");
        owner::mkdir(&state)?;
        owner::mkdir(&root)?;
        let args = [
            "--seat",
            "001",
            "--venue",
            root.to_str().unwrap(),
            "--state-dir",
            state.to_str().unwrap(),
            "--cred",
            "pilot",
        ];
        let doc = manifest::parsed(&render("nanoclaw", &args)?.0)?;
        assert_eq!(doc["venue"]["rpc_only"], true);
        let seat = &doc["seats"][0];
        assert_eq!(seat["name"], "001");
        assert_eq!(seat["credential"], "pilot");
        assert_eq!(seat["network_tier"], "restricted");
        assert_eq!(
            seat["mounts"],
            json!([{"source":state,"target":"/mnt/state","mode":"rw"}])
        );
        fs::write(state.join(".env"), b"")?;
        assert!(render("nanoclaw", &args).is_err());
        let ssh = v.0.join(".ssh");
        owner::mkdir(&ssh)?;
        assert!(shares::group_state(&ssh, &root).is_err());
        assert!(shares::group_state(&root, &root).is_err());
        Ok(())
    }
    #[test]
    fn no_replacement() -> Result {
        let v = Fixture::new()?;
        let path = v.0.join("config");
        publish(&path, "first")?;
        assert!(publish(&path, "second").is_err());
        assert_eq!(path.metadata()?.mode() & 0o777, 0o600);
        assert_eq!(fs::read_to_string(&path)?, "first");
        assert_eq!(v.0.read_dir()?.count(), 1);
        Ok(())
    }
}

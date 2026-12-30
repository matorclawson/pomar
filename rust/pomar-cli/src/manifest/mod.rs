//! Declarative, offline venue provisioning. Never wake, stop or delete a seat.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};
use venue::Venue;
mod parse;
pub(super) fn parsed(text: &str) -> Result<Value> {
    parse::parse(text)
}

fn bad() -> io::Error {
    io::Error::other("invalid manifest value")
}
fn keys(v: &Value, allowed: &str) -> Result {
    let m = v.as_object().ok_or_else(bad)?;
    for k in m.keys() {
        if !allowed.split_whitespace().any(|x| x == k) {
            return Err(io::Error::other(format!("unknown manifest key: {k}")));
        }
    }
    Ok(())
}
fn optional<'a>(v: &'a Value, k: &str, default: &'a str) -> Result<&'a str> {
    if v.get(k).is_some() {
        field(v, k)
    } else {
        Ok(default)
    }
}
fn path(s: &str) -> Result<&Path> {
    let p = Path::new(s);
    ensure(
        p.is_absolute()
            && !s.contains("//")
            && !s.ends_with('/')
            && !s.split('/').any(|c| matches!(c, "." | "..")),
        "canonical absolute path required",
    )?;
    Ok(p)
}
fn hash(v: &Value) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(v)?)))
}
fn hosts(agent: &str, tier: &str, extra: Option<&Value>) -> Result<Value> {
    let vendor = owner::vendor_hosts(agent).ok_or_else(bad)?;
    let mut names = BTreeSet::new();
    match tier {
        "airgapped" => {}
        "restricted" | "balanced" => {
            names.extend(vendor.iter().map(|h| h.to_string()));
            if tier == "balanced" {
                names.extend("api.github.com codeload.github.com crates.io files.pythonhosted.org github.com index.crates.io objects.githubusercontent.com proxy.golang.org pypi.org registry.npmjs.org static.crates.io sum.golang.org".split_whitespace().map(String::from));
            }
        }
        _ => return Err(bad()),
    }
    if let Some(x) = extra {
        for h in x.as_array().ok_or_else(bad)? {
            ensure(tier != "airgapped", "airgapped forbids extra hosts")?;
            names.insert(h.as_str().ok_or_else(bad)?.to_ascii_lowercase());
        }
    }
    ensure(names.iter().all(|h| proxy::host(h)), "invalid network host")?;
    Ok(json!(names))
}

fn package(agent: &str, spec: &Value) -> Result<Value> {
    ensure(harness(agent), "unknown harness")?;
    if let Some(lock) = spec.as_str() {
        let p = path(lock)?;
        owner::input(p)?;
        let doc = vendor::verify(p)?;
        ensure(doc["release"]["agent"] == agent, "wrong harness lock")?;
        return Ok(
            json!({"archive":p.parent().ok_or_else(bad)?.join(field(&doc,"archive")?),"sha256":doc["archive_sha256"],"version":doc["release"]["version"]}),
        );
    }
    keys(spec, "archive sha256 version")?;
    ensure(
        vendor::valid_version(field(spec, "version")?)
            && owner::digest(&mut owner::input(path(field(spec, "archive")?)?)?)?
                == field(spec, "sha256")?,
        "invalid harness version or checksum",
    )?;
    Ok(spec.clone())
}

struct Seat {
    profile: Value,
    binding: Value,
}
struct Config {
    base: Option<File>,
    root: PathBuf,
    policy: Value,
    volumes: BTreeMap<String, Value>,
    seats: BTreeMap<String, Seat>,
}
fn normalize(s: &mut Value) -> Result {
    keys(s,"name mounts cdp harness network idleTtlSecs ephemeralClone credential mode cpus memory_bytes source_bundle source_sha")?;
    ensure(
        s.get("ephemeralClone").is_none_or(|x| x == false),
        "per-task cloning requires disposable jobs",
    )?;
    if let Some(network) = s.get("network").cloned() {
        keys(&network, "tier extraAllowHosts")?;
        if let Some(t) = network.get("tier") {
            s["network_tier"] = t.clone()
        }
        if let Some(x) = network.get("extraAllowHosts") {
            s["extra_hosts"] = x.clone()
        }
    }
    let h = field(s, "harness")?;
    s["agent"] = json!(if h == "antigravity" { "agy" } else { h });
    Ok(())
}
impl Config {
    fn load(doc: Value) -> Result<Self> {
        let alpha = doc["apiVersion"] == "pomar.dev/v1alpha1" && doc["kind"] == "PomarConfig";
        if alpha {
            keys(
                &doc,
                "apiVersion kind venue defaults harnesses volumes seats",
            )?
        } else {
            keys(&doc, "schema venue defaults harnesses volumes seats")?;
            ensure(doc["schema"] == "pomar.manifest/v1", "unsupported schema")?
        }
        let v = &doc["venue"];
        keys(v, "path rpc_only idle_ttl max_active_seats disk_percent")?;
        let root = path(field(v, "path")?)?.to_owned();
        owner::before_create(&root)?;
        let parent = root.parent().ok_or_else(bad)?;
        if root.try_exists()? {
            owner::private(&root)?
        } else {
            ensure(!root.is_symlink(), "invalid venue")?
        }
        venue::ci_sockets(&root)?;
        let rpc = v
            .get("rpc_only")
            .unwrap_or(&Value::Bool(true))
            .as_bool()
            .ok_or_else(bad)?;
        let mut policy = json!({"rpc_only":rpc});
        for (k, min, max) in [
            ("idle_ttl", 0, 31536000),
            ("max_active_seats", 1, 128),
            ("disk_percent", 1, 99),
        ] {
            if let Some(n) = v.get(k) {
                ensure(
                    n.as_u64().is_some_and(|n| (min..=max).contains(&n)),
                    "invalid venue limit",
                )?;
                policy[k] = n.clone()
            }
        }
        let mut volumes = BTreeMap::new();
        if let Some(vol) = doc.get("volumes") {
            for x in vol.as_array().ok_or_else(bad)? {
                keys(x, "id size_mib class")?;
                let id = field(x, "id")?;
                let class = optional(x, "class", "attempt")?;
                ensure(
                    valid(id)
                        && matches!(class, "attempt" | "cache")
                        && matches!(x["size_mib"].as_u64(), Some(64..=1048576)),
                    "invalid volume",
                )?;
                ensure(
                    volumes
                        .insert(
                            id.to_owned(),
                            json!({"size_mib":x["size_mib"],"class":class}),
                        )
                        .is_none(),
                    "duplicate volume",
                )?;
            }
        }
        let mut packages = BTreeMap::new();
        if let Some(h) = doc.get("harnesses") {
            for (agent, x) in h.as_object().ok_or_else(bad)? {
                packages.insert(agent.clone(), package(agent, x)?);
            }
        }
        let d = &doc["defaults"];
        keys(d,"seed kernel init_ref init_digest image_ref image_digest source_bundle source_sha cpus memory_bytes network_tier")?;
        let tier = optional(d, "network_tier", "restricted")?;
        hosts("agy", tier, None)?;
        let mut defs = BTreeMap::new();
        match &doc["seats"] {
            Value::Array(a) => {
                for x in a {
                    ensure(
                        defs.insert(field(x, "name")?.to_owned(), x.clone())
                            .is_none(),
                        "duplicate seat",
                    )?
                }
            }
            Value::Object(m) => defs.extend(m.clone()),
            _ => return Err(bad()),
        }
        let mut seats = BTreeMap::new();
        let mut base = None;
        for (id, mut x) in defs {
            persistent::name(&id)?;
            persistent::preflight(&root.join("retained").join(&id))?;
            if alpha {
                normalize(&mut x)?
            } else {
                keys(&x,"name envelope mounts cdp disk_sync agent credential cpus memory_bytes source_bundle source_sha network_tier extra_hosts mode")?
            }
            ensure(optional(&x, "name", &id)? == id, "seat name mismatch")?;
            let agent = field(&x, "agent")?;
            let pkg = packages
                .get(agent)
                .ok_or_else(|| io::Error::other("missing pinned harness"))?;
            let mode = optional(&x, "mode", if rpc { "rpc" } else { "pty" })?;
            ensure(
                mode == "rpc" || (!rpc && mode == "pty"),
                "invalid mode for venue",
            )?;
            let mut binding =
                json!({"mode":mode,"credential":null,"credential_digest":null,"idle_ttl":null});
            if let Some(ttl) = x.get("idleTtlSecs") {
                ensure(
                    matches!(ttl.as_u64(), Some(0..=31536000)),
                    "invalid idle TTL",
                )?;
                binding["idle_ttl"] = ttl.clone();
            }
            if x.get("credential").is_some() {
                let c = field(&x, "credential")?;
                ensure(valid(c), "invalid credential ID")?;
                binding["credential"] = json!(c)
            }
            let seed = path(field(d, "seed")?)?;
            let device = if root.exists() {
                root.metadata()?
            } else {
                parent.metadata()?
            }
            .dev();
            ensure(
                seed.metadata()?.dev() == device,
                "seed and venue must share a filesystem",
            )?;
            ensure(
                seed.join("base.img").metadata()?.dev() == device
                    && seed.join("store").metadata()?.dev() == device,
                "seed crosses filesystem",
            )?;
            let mut pin = String::new();
            owner::input(&seed.join(".pomar-disposable-trial"))?
                .take(67)
                .read_to_string(&mut pin)?;
            let pin = pin.trim();
            let mut o = json!({"base":seed.join("base.img"),"baseSHA256":pin,"store":seed.join("store"),
    "kernel":field(d,"kernel")?,"initRef":field(d,"init_ref")?,"initDigest":field(d,"init_digest")?,
    "imageRef":field(d,"image_ref")?,"imageDigest":field(d,"image_digest")?,
    "agent":agent,"codexArchive":pkg["archive"],"codexArchiveSHA256":pkg["sha256"],
    "strictModuleProxy":true,"allowedHosts":hosts(agent,optional(&x,"network_tier",tier)?,x.get("extra_hosts"))?});
            for (src, dst) in [
                ("cpus", "cpus"),
                ("memory_bytes", "memoryBytes"),
                ("source_bundle", "sourceBundle"),
                ("source_sha", "sourceSHA"),
            ] {
                o[dst] = x.get(src).unwrap_or(&d[src]).clone()
            }
            if agent != "codex" {
                o["agentVersion"] = pkg["version"].clone()
            }
            for k in ["initDigest", "imageDigest"] {
                ensure(
                    field(&o, k)?.strip_prefix("sha256:").is_some_and(|h| {
                        h.len() == 64
                            && h.bytes()
                                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                    }),
                    "invalid OCI digest",
                )?;
            }
            if let Some(e) = x.get("envelope") {
                ensure(rpc, "an envelope requires an rpc_only venue")?;
                o["envelope"] = e.clone();
            }
            if let Some(m) = x.get("mounts") {
                let mounts = shares::resolve(m, &root, seed, false)?;
                if mounts != json!([]) {
                    o["mounts"] = mounts;
                }
            }
            if let Some(c) = x.get("cdp") {
                o["cdp"] = cdp::check(c)?;
            }
            // "fsync" is the default and leaves the profile digest unchanged.
            if let Some(sync) = x.get("disk_sync") {
                match sync.as_str() {
                    Some("full") => o["diskSync"] = json!("full"),
                    Some("fsync") => {}
                    _ => return Err(io::Error::other("disk_sync must be fsync or full")),
                }
            }
            // The seat reader refuses a profile over 64 KiB, so bound the whole
            // profile after mounts and cdp are inserted.
            ensure(
                serde_json::to_vec(&o)?.len() <= 65536,
                "generated profile too large",
            )?;
            persistent::validate(&o)?;
            owner::validate_profile(&o)?;
            owner::input(path(field(&o, "kernel")?)?)?;
            owner::branch(
                owner::input(path(field(&o, "sourceBundle")?)?)?,
                field(&o, "sourceSHA")?,
            )?;
            if base.is_none() {
                base = Some(owner::seed(Some(&root), &o)?.0)
            } else {
                ensure(
                    seats
                        .values()
                        .next()
                        .is_some_and(|s: &Seat| s.profile["baseSHA256"] == pin),
                    "seed pin changed",
                )?;
            }
            seats.insert(
                id,
                Seat {
                    profile: o,
                    binding,
                },
            );
        }
        Ok(Self {
            base,
            root,
            policy,
            volumes,
            seats,
        })
    }
}

fn compatible(a: &Value, b: &Value) -> Result {
    for key in [
        "store",
        "base",
        "baseSHA256",
        "sourceSHA",
        "sourceBundle",
        "kernel",
        "initRef",
        "initDigest",
        "imageRef",
        "imageDigest",
    ] {
        ensure(
            a[key] == b[key],
            "immutable seat inputs changed, choose a new seat",
        )?;
    }
    persistent::same_envelope(a, b)
}

fn safe_switch(row: &Value) -> Result {
    ensure(
        row["phase"] == "stopped",
        "seat active or uncertain, stop explicitly before apply",
    )
}
fn mirror_ok(file: &Path, digest: &str) -> Result<bool> {
    if file.is_symlink() {
        return Err(bad());
    }
    if !file.try_exists()? {
        return Ok(false);
    }
    let mut f = owner::input(file)?;
    let m = f.metadata()?;
    ensure(
        m.uid() == pomar_local::effective_uid()
            && m.nlink() == 1
            && m.mode() & 0o7777 == 0o600
            && m.len() <= 65536,
        "invalid generated profile custody",
    )?;
    Ok(owner::digest(&mut f)? == digest)
}
impl Config {
    fn init(&self) -> Result {
        let mut args = venue::Args::new();
        if self.policy["rpc_only"] == true {
            args.insert("rpc-only", "true");
        }
        let disk = self.policy["disk_percent"].to_string();
        let ttl = self.policy["idle_ttl"].to_string();
        let max = self.policy["max_active_seats"].to_string();
        for (k, v) in [
            ("disk-percent", disk.as_str()),
            ("idle_ttl", &ttl),
            ("max_active_seats", &max),
        ] {
            if v != "null" {
                args.insert(k, v);
            }
        }
        Venue::init(&self.root, &args)
    }
    fn reconcile(&mut self, apply: bool) -> Result<Value> {
        let mut venue = None;
        let mut objects = json!({});
        let mut warnings = vec![];
        let profiles = self.root.join(".profiles");
        if self.root.try_exists()? && self.root.read_dir()?.next().is_some() {
            let v = Venue::open(&self.root)?;
            ensure(
                self.policy["rpc_only"] == v.rpc_only(),
                "venue RPC policy conflict",
            )?;
            for (k, key) in [
                ("disk_percent", "percent"),
                ("idle_ttl", "idle_ttl"),
                ("max_active_seats", "max_active_seats"),
            ] {
                ensure(
                    self.policy.get(k).is_none_or(|x| *x == v.policy[key]),
                    "immutable venue policy mismatch",
                )?;
            }
            let report = v.report()?;
            ensure(report["unaccounted"] == 0, "unaccounted venue entries")?;
            objects = report["objects"].clone();
            for key in objects.as_object().ok_or_else(bad)?.keys() {
                if let Some(id) = key.strip_prefix("seat-") {
                    if !self.seats.contains_key(id) {
                        warnings.push(format!("unlisted seat retained: {id}"))
                    }
                }
            }
            venue = Some(v);
        }
        if profiles.try_exists()? {
            owner::private(&profiles)?;
            ensure(
                profiles.metadata()?.dev() == self.root.metadata()?.dev(),
                "wrong profile filesystem",
            )?;
        }
        let mut actions = vec![
            json!({"action":if venue.is_some(){"noop"}else{"venue.init"},"resource":"venue","id":self.root}),
        ];
        for (id, spec) in &self.volumes {
            let key = format!("volume-{id}");
            let op = if let Some(row) = objects.get(&key) {
                ensure(
                    row["disk"] == spec["size_mib"].as_u64().ok_or_else(bad)? * venue::MIB
                        && volume_class(row) == spec["class"].as_str().unwrap_or_default(),
                    "immutable volume mismatch",
                )?;
                let p = self.root.join("volumes").join(id);
                ensure(
                    row["mount_dev"] == p.join("mnt").symlink_metadata()?.dev()
                        && row["image_ino"]
                            == p.join("volume.sparseimage").symlink_metadata()?.ino(),
                    "volume mount changed",
                )?;
                "noop"
            } else {
                "volume.create"
            };
            actions.push(json!({"action":op,"resource":"volume","id":id}));
        }
        let mut blocked = false;
        for (id, seat) in &mut self.seats {
            if let Some(c) = seat.binding["credential"].as_str() {
                let v = venue.as_ref().ok_or_else(|| {
                    io::Error::other("provision credential in initialized venue first")
                })?;
                seat.binding["credential_digest"] = vault::describe(v, c)?["digest"].clone();
                let mut check = seat.binding.clone();
                check["agent"] = seat.profile["agent"].clone();
                vault::check(v, &check)?;
            }
            let digest = hash(&seat.profile)?;
            let mirrored = mirror_ok(&profiles.join(format!("{id}.json")), &digest)?;
            let mut busy = false;
            let op = if objects.get(format!("seat-{id}")).is_some() {
                let (dir, row) = persistent::load(venue.as_ref().ok_or_else(bad)?, id)?;
                let old = persistent::profile(&dir, &row)?;
                compatible(&old, &seat.profile)?;
                let changed = row["profile_digest"] != digest
                    || seat
                        .binding
                        .as_object()
                        .unwrap()
                        .iter()
                        .any(|(k, v)| row[k] != *v);
                if changed {
                    busy = safe_switch(&row).is_err();
                    if !busy && row.get("incarnation").is_some() {
                        let d = persistent::runtime(&dir, &row)?;
                        ensure(
                            row["clean"] == true
                                && persistent::status(&d, &row)?["vm_stopped"] == "true"
                                && read(&d.join("metrics/trial.json"))?["remaining"] == 0,
                            "missing prior teardown proof",
                        )?;
                    }
                    "seat.switch"
                } else if !mirrored {
                    "profile.update"
                } else {
                    "noop"
                }
            } else {
                "seat.create"
            };
            blocked |= busy;
            actions.push(json!({"action":op,"resource":"seat","id":id,"profile_digest":digest,"blocked":busy,"allowed_hosts":seat.profile["allowedHosts"],"mounts":seat.profile.get("mounts").cloned().unwrap_or(json!([])),"cdp_configured":seat.profile.get("cdp").is_some(),"disk_sync":seat.profile.get("diskSync").cloned().unwrap_or(json!("fsync"))}));
        }
        let changes = actions.iter().filter(|x| x["action"] != "noop").count();
        if apply && changes != 0 {
            ensure(
                !blocked,
                "seat active or uncertain, stop explicitly before apply",
            )?;
            ensure(
                cfg!(target_os = "macos") || self.volumes.is_empty(),
                "APFS requires macOS",
            )?;
            if venue.is_none() {
                self.init()?;
                venue = Some(Venue::open(&self.root)?)
            }
            let v = venue.as_ref().ok_or_else(bad)?;
            for action in &actions {
                let id = field(action, "id")?;
                let op = field(action, "action")?;
                match op {
                    "noop" | "venue.init" => continue,
                    "volume.create" => {
                        let spec = &self.volumes[id];
                        let size = spec["size_mib"].to_string();
                        venue::volume(
                            v,
                            "create",
                            &venue::Args::from([
                                ("id", id),
                                ("size-mib", &size),
                                ("class", field(spec, "class")?),
                            ]),
                        )?;
                    }
                    _ => {
                        let seat = &self.seats[id];
                        if !profiles.try_exists()? {
                            owner::mkdir(&profiles)?
                        }
                        owner::private(&profiles)?;
                        ensure(
                            profiles.metadata()?.dev() == v.root.metadata()?.dev(),
                            "wrong profile filesystem",
                        )?;
                        let tmp = profiles.join(persistent::random("pending")?);
                        save(&tmp, &seat.profile)?;
                        fs::rename(tmp, profiles.join(format!("{id}.json")))?;
                        File::open(&profiles)?.sync_all()?;
                        if op == "seat.create" {
                            let base = self.base.as_ref().ok_or_else(bad)?.try_clone()?;
                            persistent::create_locked(v, id, &seat.profile, base, &seat.binding)?;
                        } else if op == "seat.switch" {
                            let (dir, mut row) = persistent::load(v, id)?;
                            safe_switch(&row)?;
                            let file = persistent::random("profile")?;
                            save(&dir.join(&file), &seat.profile)?;
                            File::open(&dir)?.sync_all()?;
                            row["profile_file"] = json!(file);
                            row["profile_digest"] = action["profile_digest"].clone();
                            row["agent"] = seat.profile["agent"].clone();
                            for (k, x) in seat.binding.as_object().unwrap() {
                                row[k] = x.clone()
                            }
                            v.put(&row)?;
                        }
                    }
                }
            }
        }
        Ok(
            json!({"actions":actions,"warnings":warnings,"changes":changes,"blocked":blocked,"applied":apply}),
        )
    }
}
pub(super) fn command(apply: bool, args: &[&str]) -> Result {
    let file = match args {
        ["-f", file] | ["-f", file, "--json"] => *file,
        _ => return Err(io::Error::other("expected -f FILE [--json]")),
    };
    let file = Path::new(file);
    ensure(!file.is_symlink(), "symlink manifest refused")?;
    let f = owner::input(&file.canonicalize()?)?;
    let m = f.metadata()?;
    ensure(
        m.uid() == pomar_local::effective_uid()
            && matches!(m.mode() & 0o7777, 0o600 | 0o644)
            && m.len() <= 65536,
        "manifest must be owner 0600 or 0644",
    )?;
    let mut text = String::new();
    f.take(65537).read_to_string(&mut text)?;
    let report = Config::load(parse::parse(&text)?)?.reconcile(apply)?;
    if args.len() == 3 {
        println!("{report}")
    } else {
        for action in report["actions"].as_array().unwrap() {
            println!(
                "{} {} {}{}",
                field(action, "action")?,
                field(action, "resource")?,
                field(action, "id")?,
                if action["blocked"] == true {
                    " (blocked: active or uncertain)"
                } else {
                    ""
                }
            );
            if let Some(shares) = action["mounts"].as_array() {
                for m in shares {
                    println!(
                        "  {} -> {} ({})",
                        field(m, "source")?,
                        field(m, "destination")?,
                        if m["readOnly"] == true { "ro" } else { "rw" }
                    );
                }
            }
        }
        for w in report["warnings"].as_array().unwrap() {
            println!("warning: {}", w.as_str().unwrap())
        }
        println!("{} changes", report["changes"]);
    }
    Ok(())
}

// Volume records written before Slice 27 omit the class; they were attempt
// volumes, which is also the manifest default.
fn volume_class(row: &Value) -> &str {
    row["class"].as_str().unwrap_or("attempt")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn networks() -> Result {
        assert_eq!(
            hosts("agy", "restricted", None)?.as_array().unwrap().len(),
            4
        );
        assert_eq!(
            hosts("codex", "balanced", None)?.as_array().unwrap().len(),
            14
        );
        assert_eq!(
            hosts(
                "claude",
                "restricted",
                Some(&json!(["Z.test", "api.anthropic.com", "z.test"]))
            )?,
            json!(["api.anthropic.com", "z.test"])
        );
        assert_eq!(hosts("agy", "airgapped", None)?, json!([]));
        for h in ["bad.test:443", "*.test", "127.0.0.1", "x@y.test"] {
            assert!(hosts("agy", "restricted", Some(&json!([h]))).is_err())
        }
        assert!(hosts("agy", "airgapped", Some(&json!(["z.test"]))).is_err());
        Ok(())
    }
    #[test]
    fn an_envelope_is_fixed_at_creation() {
        let plain = json!({});
        let reviewer = json!({"envelope":"reviewer"});
        assert!(compatible(&reviewer, &reviewer).is_ok());
        assert!(compatible(&reviewer, &plain).is_err());
        assert!(compatible(&plain, &reviewer).is_err());
    }
    #[test]
    fn fences() {
        for p in [
            "relative",
            "/tmp/../target",
            "/tmp//target",
            "/tmp/./target",
        ] {
            assert!(path(p).is_err())
        }
        for phase in ["starting", "running", "stopping", "uncertain"] {
            assert!(safe_switch(&json!({"phase":phase})).is_err())
        }
        assert!(safe_switch(&json!({"phase":"stopped"})).is_ok());
    }
    #[test]
    fn legacy_volume_without_class_is_an_attempt_volume() {
        assert_eq!(volume_class(&json!({"kind":"volume","disk":1})), "attempt");
        assert_eq!(volume_class(&json!({"class":"cache"})), "cache");
        assert_eq!(volume_class(&json!({"class":null})), "attempt");
    }

    #[test]
    fn read_only_then_noop() -> Result {
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(persistent::random("plan")?);
        let mut config = Config::load(
            json!({"schema":"pomar.manifest/v1","venue":{"path":root,"max_active_seats":2,"idle_ttl":120},"defaults":{},"seats":{}}),
        )?;
        let first = config.reconcile(false)?;
        assert_eq!(first, config.reconcile(false)?);
        assert!(!root.exists());
        assert_eq!(config.reconcile(true)?["changes"], 1);
        let t = root.metadata()?.modified()?;
        assert_eq!(config.reconcile(true)?["changes"], 0);
        assert_eq!(root.metadata()?.modified()?, t);
        fs::remove_dir_all(root)
    }
}

//! One private venue per host. Serialize only ledger mutations, never the VM lifetime.
use super::*;
use pomar_capacity::host::Host;
use std::{collections::BTreeMap, os::fd::AsRawFd, path::PathBuf};
pub const MIB: u64 = 1 << 20;
pub type Args<'a> = BTreeMap<&'a str, &'a str>;
pub fn arg<'a>(a: &Args<'a>, k: &str) -> Result<&'a str> {
    a.get(k)
        .copied()
        .ok_or_else(|| io::Error::other(format!("missing -{k}")))
}
fn number(v: &Value, k: &str) -> Result<u64> {
    v[k].as_u64()
        .ok_or_else(|| io::Error::other("invalid resource value"))
}
pub fn size(a: &Args, default: u64) -> Result<u64> {
    let n = a
        .get("size-mib")
        .map_or(Ok(default), |s| s.parse::<u64>().map_err(io::Error::other))?;
    ensure((64..=1048576).contains(&n), "size must be 64..1048576 MiB")?;
    Ok(n * MIB)
}
#[allow(clippy::unnecessary_cast)] // libc integer widths vary between Darwin and Linux.
fn hardware() -> Result<Host> {
    // SAFETY: sysconf reads scalar system settings.
    let cpus = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) } as i64;
    #[cfg(target_os = "macos")]
    let mem = {
        let mut bytes = 0u64;
        let mut len = 8;
        // SAFETY: the destination is a u64 and its size is supplied to sysctl.
        if unsafe {
            libc::sysctlbyname(
                c"hw.memsize".as_ptr(),
                (&mut bytes as *mut u64).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        i64::try_from(bytes).unwrap_or(0)
    };
    #[cfg(not(target_os = "macos"))]
    let mem = unsafe {
        libc::sysconf(libc::_SC_PHYS_PAGES).saturating_mul(libc::sysconf(libc::_SC_PAGESIZE))
    };
    ensure(cpus > 0 && mem > 0, "hardware unavailable")?;
    Ok(Host::from_hardware(cpus, mem))
}
/// `v-` and 16 lowercase hex digits, as `persistent::random` writes them.
fn venue_id(s: &str) -> bool {
    s.strip_prefix("v-").is_some_and(|hex| {
        hex.len() == 16 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}
/// Where `identify` writes before renaming. What an interrupted run can leave
/// there blocks nothing, so nothing has to be deleted.
const IDENTIFY: &str = ".identify";
const LEFTOVERS: usize = 16;
const LEFTOVER_BYTES: u64 = 4096;
/// The entries in `identify`'s directory that accounting cannot pass over: all
/// but a few small regular files under the names it writes.
fn strays(dir: &Path) -> Result<u64> {
    let (mut left, mut strays) = (0usize, 0u64);
    for entry in dir.read_dir()? {
        let entry = entry?;
        let named = entry
            .file_name()
            .to_str()
            .and_then(|n| n.strip_prefix("policy-"))
            .is_some_and(|hex| venue_id(&format!("v-{hex}")));
        // Neither call follows a symlink.
        if named && entry.file_type()?.is_file() && entry.metadata()?.len() <= LEFTOVER_BYTES {
            left += 1;
        } else {
            strays += 1;
        }
    }
    Ok(strays + left.saturating_sub(LEFTOVERS) as u64)
}
/// Opens a file only its owner can read or write, under one name.
fn custody(path: &Path) -> Result<File> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    ensure(
        meta.is_file()
            && meta.uid() == pomar_local::effective_uid()
            && meta.nlink() == 1
            && meta.mode() & 0o7777 == 0o600,
        "venue policy and its backup must be private single-link files",
    )?;
    Ok(file)
}
/// The policy as it was before `identify`. It lives in the daemon's directory,
/// which accounting in every version passes over.
const BACKUP: &str = "venue.json.pre-identity";
const DIRS: [&str; 4] = ["volumes", "images", "bases", "ledger"];
const POLICY: &str = "venue.json";
pub struct Venue {
    pub root: PathBuf,
    lock: File,
    pub(super) policy: Value,
}
fn path_text(p: &Path) -> Result<&str> {
    p.to_str().ok_or_else(|| io::Error::other("invalid path"))
}
fn sync(dir: &Path) -> Result {
    File::open(dir)?.sync_all()
}
fn record(path: &Path, v: &Value) -> Result {
    let dir = path.parent().unwrap();
    let tmp = dir.join(".pending");
    save(&tmp, v)?;
    fs::rename(tmp, path)?;
    sync(dir)
}
fn dir_for(kind: &str) -> Result<&'static str> {
    match kind {
        "ci" => Ok("attempts"),
        "seat" => Ok("retained"),
        "volume" => Ok("volumes"),
        "image" => Ok("images"),
        "base" => Ok("bases"),
        _ => Err(io::Error::other("unknown object kind")),
    }
}
fn key(kind: &str, id: &str) -> Result<String> {
    ensure(
        valid(id) && matches!(kind, "volume" | "image" | "base" | "trial" | "seat" | "ci"),
        "invalid object identity",
    )?;
    Ok(format!("{kind}-{id}"))
}
fn lock_root(root: &Path) -> Result<File> {
    let f = root_file(root)?;
    f.lock()?;
    Ok(f)
}
fn root_file(root: &Path) -> Result<File> {
    owner::private(root)?;
    owner::venue_path(root)?;
    let f = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(root)?;
    Ok(f)
}
impl Venue {
    pub(crate) fn rpc_only(&self) -> bool {
        self.policy["rpc_only"] == true
    }
    pub(super) fn init(root: &Path, a: &Args) -> Result {
        Self::init_with(root, a, sync)
    }
    fn init_with(root: &Path, a: &Args, sync: impl Fn(&Path) -> Result) -> Result {
        let mut host = hardware()?;
        if a.contains_key("cpus") || a.contains_key("memory-mib") {
            let n = |k| arg(a, k)?.parse::<i64>().map_err(io::Error::other);
            host = host
                .with_budget(n("cpus")?, n("memory-mib")?.saturating_mul(MIB as i64))
                .map_err(io::Error::other)?;
        }
        let limit = a.get("disk-percent").copied().unwrap_or("85");
        let disk = pomar_capacity::parse_disk_limit("venue", limit.as_bytes());
        ensure(disk.source == "venue", "disk limit must be 1..99")?;
        if !root.try_exists()? {
            owner::before_create(root)?;
            owner::mkdir(root)?
        }
        let _lock = lock_root(root)?;
        if root.join(POLICY).try_exists()? {
            ensure(a.len() == 1 && a.contains_key("root"), "already initialized")?;
            // An earlier init may have renamed the policy into place and then
            // failed to sync; do not report success until it is durable.
            return sync(root);
        }
        ensure(
            root.read_dir()?.next().is_none(),
            "venue needs an empty private directory",
        )?;
        for name in DIRS {
            owner::mkdir(&root.join(name))?
        }
        // Older CLIs must refuse restricted venues instead of silently
        // ignoring a new policy field on an otherwise valid v1 venue.
        let rpc_only = a.contains_key("rpc-only");
        let version = if rpc_only { 2 } else { 1 };
        let mut policy = json!({"version":version,"rpc_only":rpc_only,"cpus":host.cpu_slots,"memory":host.memory_bytes,"percent":disk.percent});
        for key in ["idle_ttl","max_active_seats"] {
            if let Some(n)=a.get(key) { policy[key]=json!(n.parse::<u64>().map_err(io::Error::other)?); }
        }
        policy["venue_id"] = json!(persistent::random("v")?);
        record(&root.join(POLICY),&policy)
    }
    /// The migration for a venue made before identifiers. It runs offline and
    /// backs up the policy first. An identifier never changes; a copied venue
    /// directory carries its source's.
    fn identify(&mut self) -> Result {
        self.identify_with(sync)
    }
    fn identify_with(&mut self, sync: impl Fn(&Path) -> Result) -> Result {
        if self.policy.get("venue_id").is_none() {
            let home = self.root.join(".control");
            let _offline = self.offline(&home)?;
            self.back_up(&home, &sync)?;
            self.policy["venue_id"] = json!(persistent::random("v")?);
            let dir = self.root.join(IDENTIFY);
            if !dir.try_exists()? {
                owner::mkdir(&dir)?;
            }
            owner::private(&dir)?;
            let tmp = dir.join(persistent::random("policy")?);
            save(&tmp, &self.policy)?;
            fs::rename(tmp, self.root.join(POLICY))?;
            // Only an empty directory goes; an older CLI would not expect it.
            let _ = fs::remove_dir(dir);
        }
        // Also when the identifier is already there: an earlier run may have
        // renamed it into place and then failed to sync.
        sync(&self.root)
    }
    /// Holds off a daemon, and refuses unless the ledger accounts for everything
    /// and shows nothing running, reserved or uncertain.
    fn offline(&self, home: &Path) -> Result<File> {
        if !home.try_exists()? {
            owner::mkdir(home)?;
        }
        owner::private(home)?;
        let daemon = File::open(home)?;
        daemon
            .try_lock()
            .map_err(|_| io::Error::other("stop the daemon before identifying the venue"))?;
        let report = self.report()?;
        let quiet = report["objects"].as_object().is_some_and(|items| {
            items.values().all(|v| {
                v["state"] == "ready"
                    && v["cpus"] == 0
                    && v["memory"] == 0
                    && v["phase"] != "uncertain"
                    && (v["kind"] != "seat" || v["phase"] == "stopped")
            })
        });
        ensure(
            report["unaccounted"] == 0 && quiet,
            "stop every machine and resolve unaccounted state before identifying the venue",
        )?;
        Ok(daemon)
    }
    /// Makes the policy's exact bytes durable in `home`. An earlier backup is
    /// never replaced.
    fn back_up(&self, home: &Path, sync: &impl Fn(&Path) -> Result) -> Result {
        let (locked, named) = (self.lock.metadata()?, self.root.symlink_metadata()?);
        ensure(
            locked.dev() == named.dev() && locked.ino() == named.ino(),
            "venue directory changed",
        )?;
        let mut old = vec![];
        custody(&self.root.join(POLICY))?.read_to_end(&mut old)?;
        let backup = home.join(BACKUP);
        if backup.try_exists()? || backup.is_symlink() {
            let mut file = custody(&backup)?;
            let mut kept = vec![];
            (&mut file).take(65537).read_to_end(&mut kept)?;
            ensure(
                kept == old,
                "an earlier venue policy backup differs; inspect both",
            )?;
            file.sync_all()?;
        } else {
            let tmp = home.join(persistent::random("backup")?);
            let mut file = File::options()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&tmp)?;
            file.write_all(&old)?;
            file.sync_all()?;
            fs::rename(tmp, backup)?;
        }
        sync(home)?;
        sync(&self.root)
    }
    pub fn open(root: &Path) -> Result<Self> {
        Self::locked(root, lock_root(root)?)
    }
    /// The venue if nothing holds it now, for a caller that must not wait.
    pub(crate) fn try_open(root: &Path) -> Result<Self> {
        let f = root_file(root)?;
        f.try_lock()?;
        Self::locked(root, f)
    }
    fn locked(root: &Path, lock: File) -> Result<Self> {
        let policy = read(&root.join(POLICY))?;
        ensure(
            ((policy["version"] == 1 && policy.get("rpc_only").is_none_or(|v| v == false))
                || (policy["version"] == 2 && policy["rpc_only"] == true))
                && (1..100).contains(&number(&policy, "percent")?)
                && policy
                    .get("venue_id")
                    .is_none_or(|v| v.as_str().is_some_and(venue_id)),
            "invalid venue policy",
        )?;
        for name in DIRS {
            owner::private(&root.join(name))?
        }
        for name in ["retained", "credentials", "attempts"] {
            let path = root.join(name);
            if path.try_exists()? || path.is_symlink() {
                owner::private(&path)?;
            }
        }
        // Every ledger write holds this lock, so one still pending here was
        // interrupted before it took effect. Left behind, it would refuse the
        // next write and every admission.
        let ledger = root.join("ledger");
        let pending = ledger.join(".pending");
        if pending.symlink_metadata().is_ok_and(|m| m.is_file()) {
            fs::remove_file(pending)?;
            sync(&ledger)?;
        }
        Ok(Self {
            root: root.into(),
            lock,
            policy,
        })
    }
    fn ledger(&self, k: &str) -> PathBuf {
        self.root.join("ledger").join(k)
    }
    pub fn object(&self, kind: &str, id: &str) -> Result<PathBuf> {
        key(kind, id)?;
        Ok(self.root.join(dir_for(kind)?).join(id))
    }
    pub fn put(&self, v: &Value) -> Result {
        let k = key(field(v, "kind")?, field(v, "id")?)?;
        record(&self.ledger(&k), v)
    }
    pub fn item(&self, kind: &str, id: &str) -> Result<Value> {
        let v = read(&self.ledger(&key(kind, id)?))?;
        ensure(
            v["kind"] == kind && v["id"] == id,
            "ledger identity mismatch",
        )?;
        Ok(v)
    }
    pub(crate) fn remove(&self, k: &str) -> Result {
        fs::remove_file(self.ledger(k))?;
        sync(&self.root.join("ledger"))
    }
    #[allow(clippy::unnecessary_cast)] // statvfs field widths are target-specific.
    pub fn report(&self) -> Result<Value> {
        let host = hardware()?;
        let cpu = number(&self.policy, "cpus")?.min(host.cpu_slots as u64);
        let mem = number(&self.policy, "memory")?.min(host.memory_bytes as u64);
        let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        // SAFETY: lock remains open and fstatvfs initializes stat on success.
        let st = unsafe {
            if libc::fstatvfs(self.lock.as_raw_fd(), stat.as_mut_ptr()) != 0 {
                return Err(io::Error::last_os_error());
            }
            stat.assume_init()
        };
        let unit = st.f_frsize as u64;
        let free = (st.f_bavail as u64).saturating_mul(unit);
        let floor = ((st.f_blocks as u128)
            * unit as u128
            * (100 - number(&self.policy, "percent")? as u128)
            / 100)
            .min(u64::MAX as u128) as u64;
        let mut used = [0u64; 3];
        let mut totals = [0u64; 3];
        let mut future = 0u64;
        let mut issues = 0;
        let mut items = BTreeMap::new();
        for e in self.root.read_dir()? {
            let e = e?;
            let n = e.file_name();
            let n = n.to_string_lossy();
            if n == IDENTIFY {
                owner::private(&e.path())?;
                issues += strays(&e.path())?;
                continue;
            }
            if n == ".control" || n == ".profiles" {
                owner::private(&e.path())?;
                continue;
            }
            if n.ends_with(".sock") {
                use std::os::unix::fs::FileTypeExt;
                let m = fs::symlink_metadata(e.path())?;
                if m.file_type().is_socket() && m.uid() == pomar_local::effective_uid()
                    && m.mode() & 0o7777 == 0o600
                    && read(&self.root.join(".control/listener")).is_ok_and(|pin|
                        pin["dev"] == m.dev() && pin["ino"] == m.ino()
                        && pin["path"] == e.path().to_string_lossy().as_ref())
                {
                    continue;
                }
            }
            if n != POLICY
                && n != "retained"
                && n != "attempts"
                && n != "credentials"
                && n != "ci-key.pk8"
                && !DIRS.contains(&n.as_ref())
            {
                issues += 1
            }
        }
        for e in self.root.join("ledger").read_dir()? {
            let e = e?;
            let mut v = read(&e.path())?;
            let kind = field(&v, "kind")?;
            let id = field(&v, "id")?;
            let k = key(kind, id)?;
            ensure(
                e.file_name() == k.as_str()
                    && matches!(field(&v, "class")?, "attempt" | "cache" | "retained"),
                "invalid ledger record",
            )?;
            if kind != "trial" {
                let p = self.object(kind, id)?;
                if (kind == "seat" && crate::persistent::disk(&p, &v).is_err())
                    || v["state"] != "ready"
                    || owner::private(&p).is_err()
                    || !p
                        .metadata()
                        .is_ok_and(|m| v["ino"] == m.ino() && v["dev"] == m.dev())
                {
                    issues += 1
                } else if kind == "seat" || kind == "ci" {
                    let is_seat = kind == "seat";
                    let allocated = if is_seat {
                        allocated_file(&p.join("workspace.ext4"))?
                    } else {
                        attempt_bytes(&p, 0)?
                    };
                    let active = number(&v, "cpus")? > 0;
                    let reserve = if active {
                        ACTIVE_DISK_HEADROOM + if is_seat { 0 } else { CI_EXPORT }
                    } else {
                        0
                    };
                    let logical = v
                        .get("logical_disk")
                        .and_then(Value::as_u64)
                        .unwrap_or(if is_seat { number(&v, "disk")? } else { 0 });
                    for (i, (field, n)) in [
                        ("physical_disk_bytes", allocated),
                        ("logical_disk_bytes", logical),
                        ("headroom_bytes", reserve),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        totals[i] = totals[i].saturating_add(n);
                        v[field] = json!(n);
                    }
                    v["allocated_disk"] = json!(allocated);
                    v["disk_headroom"] = json!(reserve);
                    v["disk"] = json!(allocated.saturating_add(reserve));
                }
            } else if v["state"] != "reserved" {
                issues += 1
            }
            // Allocated blocks are already excluded by f_bavail.
            future =
                future.saturating_add(v["disk_headroom"].as_u64().unwrap_or(number(&v, "disk")?));
            for (i, n) in ["cpus", "memory", "disk"].iter().enumerate() {
                used[i] = used[i].saturating_add(number(&v, n)?)
            }
            items.insert(k, v);
        }
        for kind in ["volume", "image", "base", "seat", "ci"] {
            if kind == "seat" || kind == "ci" {
                let root = self.root.join(dir_for(kind)?);
                if matches!(root.symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound) {
                    continue;
                }
                owner::private(&root)?;
            }
            for e in self.root.join(dir_for(kind)?).read_dir()? {
                let id = e?.file_name();
                if !items.contains_key(&format!("{kind}-{}", id.to_string_lossy())) {
                    issues += 1
                }
            }
        }
        let avail = [
            cpu.saturating_sub(used[0]),
            mem.saturating_sub(used[1]),
            free.saturating_sub(floor).saturating_sub(future),
        ];
        Ok(
            json!({"venue_id":self.policy["venue_id"],"migration_required":self.policy.get("venue_id").is_none(),"rpc_only":self.rpc_only(),"physical_disk_bytes":totals[0],"logical_disk_bytes":totals[1],"headroom_bytes":totals[2],"healthy":issues==0 && used[0]<=cpu && used[1]<=mem && free>=floor.saturating_add(future),"disk_promised_bytes":future,"unaccounted":issues,"cpu_slots":cpu,"memory_bytes":mem,"disk_free_bytes":free,"disk_percent":self.policy["percent"],"reserved":{"cpus":used[0],"memory":used[1],"disk":used[2]},"available":{"cpus":avail[0],"memory":avail[1],"disk":avail[2]},"objects":items}),
        )
    }
    pub fn admit(&self, c: u64, m: u64, d: u64) -> Result {
        let r = self.report()?;
        let a = &r["available"];
        ensure(
            r["healthy"] == true
                && c <= number(a, "cpus")?
                && m <= number(a, "memory")?
                && d <= number(a, "disk")?,
            "insufficient capacity or inconsistent venue",
        )
    }
    pub fn begin(&self, kind: &str, id: &str, disk: u64) -> Result<Value> {
        let k = key(kind, id)?;
        let path = self.object(kind, id)?;
        ensure(
            !self.ledger(&k).try_exists()? && !path.try_exists()?,
            "object exists",
        )?;
        self.admit(0, 0, disk)?;
        let mut v = json!({"kind":kind,"id":id,"class":if kind=="seat"{"retained"}else if kind=="volume"{"attempt"}else{"cache"},"state":"creating","cpus":0,"memory":0,"disk":disk});
        self.put(&v)?;
        owner::mkdir(&path)?;
        let m = path.metadata()?;
        v["ino"] = json!(m.ino());
        v["dev"] = json!(m.dev());
        self.put(&v)?;
        Ok(v)
    }
    pub fn finish(&self, mut v: Value) -> Result<Value> {
        v["state"] = json!("ready");
        self.put(&v)?;
        Ok(v)
    }
    pub fn abort(&self, v: &Value) -> Result {
        let kind = field(v, "kind")?;
        let id = field(v, "id")?;
        let p = self.object(kind, id)?;
        owner::private(&p)?;
        let m = p.metadata()?;
        ensure(
            v["ino"] == m.ino()
                && v["dev"] == m.dev()
                && v["state"] == "creating"
                && kind != "volume",
            "object changed",
        )?;
        fs::remove_dir_all(p)?;
        self.remove(&key(kind, id)?)
    }
    fn reserve(&self, id: &str, c: u64, m: u64, d: u64) -> Result {
        ensure(
            c > 0 && m > 0 && !self.ledger(&key("trial", id)?).try_exists()?,
            "invalid reservation",
        )?;
        self.admit(c, m, d)?;
        self.put(&json!({"kind":"trial","id":id,"state":"reserved","class":"attempt","cpus":c,"memory":m,"disk":d,"owner_pid":std::process::id()}))
    }
}
pub struct Reservation(PathBuf, String);
impl Reservation {
    pub fn start(d: &Path, opts: &Value, bytes: u64) -> Result<Option<Self>> {
        let Some(root) = std::env::var_os("POMAR_VENUE").map(PathBuf::from) else {
            return Ok(None);
        };
        let id = field(opts, "incarnation")?;
        let v = Venue::open(&root)?;
        ensure(
            d.metadata()?.dev() == v.lock.metadata()?.dev(),
            "scratch must share venue filesystem",
        )?;
        v.reserve(
            id,
            number(opts, "cpus")?,
            number(opts, "memoryBytes")?,
            bytes,
        )?;
        Ok(Some(Self(root, id.into())))
    }
    pub fn release(self) -> Result {
        let v = Venue::open(&self.0)?;
        let item = v.item("trial", &self.1)?;
        ensure(
            item["owner_pid"] == std::process::id(),
            "reservation ownership changed",
        )?;
        v.remove(&key("trial", &self.1)?)
    }
}

fn disk(args: &[&str]) -> Result {
    let ok = std::process::Command::new("/usr/bin/hdiutil")
        .args(args)
        .env_clear()
        .stdin(std::process::Stdio::null())
        .output()?
        .status
        .success();
    ensure(ok, "APFS disk operation failed")
}
pub(super) fn volume(v: &Venue, action: &str, a: &Args) -> Result<Value> {
    let id = arg(a, "id")?;
    let p = v.object("volume", id)?;
    let img = p.join("volume.sparseimage");
    let mnt = p.join("mnt");
    ensure(cfg!(target_os = "macos"), "APFS volumes require macOS")?;
    if action == "create" {
        arg(a, "size-mib")?;
        let bytes = size(a, 0)?;
        let mut rec = v.begin("volume", id, bytes)?;
        owner::mkdir(&mnt)?;
        disk(&[
            "create",
            "-size",
            &format!("{}m", bytes / MIB),
            "-type",
            "SPARSE",
            "-fs",
            "APFS",
            "-volname",
            &format!("pomar-{id}"),
            path_text(&img)?,
        ])?;
        disk(&[
            "attach",
            "-nobrowse",
            "-noautoopen",
            "-owners",
            "on",
            "-mountpoint",
            path_text(&mnt)?,
            path_text(&img)?,
        ])?;
        let mounted = mnt.symlink_metadata()?;
        ensure(
            mounted.is_dir() && mounted.dev() != p.metadata()?.dev(),
            "no APFS mount",
        )?;
        rec["class"] = json!(a.get("class").copied().unwrap_or("attempt"));
        rec["mount_dev"] = json!(mounted.dev());
        rec["image_ino"] = json!(img.symlink_metadata()?.ino());
        rec["mount"] = json!(mnt);
        v.finish(rec)
    } else {
        let mut rec = v.item("volume", id)?;
        owner::private(&p)?;
        let m = p.metadata()?;
        let file = img.symlink_metadata()?;
        let mount = mnt.symlink_metadata()?;
        ensure(
            rec["state"] == "ready"
                && rec["ino"] == m.ino()
                && rec["dev"] == m.dev()
                && file.is_file()
                && file.nlink() == 1
                && rec["image_ino"] == file.ino()
                && mount.is_dir()
                && mount.dev() != m.dev()
                && rec["mount_dev"] == mount.dev()
                && p.read_dir()?.count() == 2,
            "volume identity mismatch",
        )?;
        disk(&["detach", path_text(&mnt)?])?;
        ensure(
            mnt.symlink_metadata()?.dev() == m.dev(),
            "mount still active",
        )?;
        rec["state"] = json!("removing");
        v.put(&rec)?;
        fs::remove_dir(mnt)?;
        fs::remove_file(img)?;
        fs::remove_dir(p)?;
        v.remove(&key("volume", id)?)?;
        Ok(json!({"removed":id}))
    }
}

pub fn command(args: &[&str]) -> Result {
    let (op, flags) = match args {
        [op @ ("doctor" | "health" | "status"), rest @ ..] => (*op, rest),
        ["attempt", "capacity", rest @ ..] => ("status", rest),
        ["venue", op @ ("init" | "status" | "classify" | "identify"), rest @ ..] => {
            (if *op == "status" { "venue-status" } else { *op }, rest)
        }
        ["volume", op @ ("create" | "rm"), rest @ ..] => (*op, rest),
        ["image", op @ ("check" | "load"), rest @ ..] => (*op, rest),
        ["base", "build", rest @ ..] => ("build", rest),
        _ => return Err(io::Error::other("unknown command, see pomar help")),
    };
    let allowed = match op {
        "init" => "root cpus memory-mib disk-percent",
        "classify" => "root kind id class",
        "create" => "root id size-mib",
        "rm" => "root id",
        "check" => "layout digest files",
        "load" => "root layout digest files name host-bin",
        "build" => "root image size-mib host-bin",
        _ => "root",
    };
    let mut a = Args::new();
    let mut f = flags;
    let mut json_flag = false;
    while let Some((&flag, rest)) = f.split_first() {
        if flag == "--rpc-only" && op == "init" {
            ensure(a.insert("rpc-only", "true").is_none(), "duplicate --rpc-only")?;
            f = rest;
            continue;
        }
        if flag == "-json" && !json_flag && matches!(op, "doctor" | "health" | "status") {
            json_flag = true;
            f = rest;
            continue;
        }
        let k = flag
            .strip_prefix("--")
            .or_else(|| flag.strip_prefix('-'))
            .unwrap_or("");
        let (&val, next) = rest
            .split_first()
            .ok_or_else(|| io::Error::other("missing option value"))?;
        ensure(
            allowed.split_whitespace().any(|s| s == k)
                && !val.is_empty()
                && !val.starts_with('-')
                && a.insert(k, val).is_none(),
            "invalid or repeated option",
        )?;
        f = next;
    }
    if op == "check" {
        println!("{}", images::check(&a)?);
        return Ok(());
    }
    let root = a
        .get("root")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("POMAR_VENUE").map(PathBuf::from))
        .ok_or_else(|| io::Error::other("set POMAR_VENUE or specify -root DIR"))?;
    if op == "init" {
        // Existing overlong venues remain open for inspection and recovery.
        ci_sockets(&root)?;
        Venue::init(&root, &a)?
    }
    let mut v = Venue::open(&root)?;
    if op == "identify" {
        v.identify()?;
    }
    let r = match op {
        "classify" => {
            let kind = arg(&a, "kind")?;
            dir_for(kind)?;
            let mut rec = v.item(kind, arg(&a, "id")?)?;
            let class = arg(&a, "class")?;
            ensure(
                kind != "ci"
                    && kind != "seat"
                    && rec["state"] == "ready"
                    && matches!(class, "attempt" | "cache"),
                "invalid class or state",
            )?;
            rec["class"] = json!(class);
            v.put(&rec)?;
            rec
        }
        "create" | "rm" => volume(&v, op, &a)?,
        "load" | "build" => images::manage(&v, op, &a)?,
        _ => {
            let mut report = v.report()?;
            if op == "doctor" || op == "health" {
                let bin = owner::kit()?;
                report["host_present"] = json!(bin.join("pomar-host").is_file());
                report["guest_present"] = json!(bin.join("guestd").is_file());
                report["scope"] = json!("local venue");
            }
            report
        }
    };
    println!("{r}");
    if op == "venue-status" && r["unaccounted"] != 0 {
        std::process::exit(3)
    }
    if matches!(op, "health" | "doctor") {
        ensure(r["healthy"] == true, "unhealthy venue")?
    }
    Ok(())
}

pub const ACTIVE_DISK_HEADROOM: u64 = 256 * MIB;
pub const CI_EXPORT: u64 = 16 * MIB;
pub fn allocated_file(p: &Path) -> Result<u64> {
    let st = p.symlink_metadata()?;
    ensure(st.is_file(), "expected regular disk")?;
    Ok(st.blocks().saturating_mul(512))
}
fn attempt_bytes(p: &Path, level: usize) -> Result<u64> {
    ensure(level <= 72, "attempt path depth")?;
    let mut bytes = 0u64;
    for entry in p.read_dir()? {
        let path = entry?.path();
        let next = (|| -> Result<u64> {
            let st = path.symlink_metadata()?;
            if st.is_dir() {
                return attempt_bytes(&path, level + 1);
            }
            Ok(if st.is_file() {
                st.blocks().saturating_mul(512)
            } else {
                0
            })
        })();
        match next {
            Ok(n) => bytes = bytes.saturating_add(n),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dir(name: &str) -> Result<PathBuf> {
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pm-{name}-{}", std::process::id()));
        Venue::init(&root, &Args::from([("disk-percent", "99")]))?;
        Ok(root)
    }
    #[test]
    fn rpc_policy_is_persistent_and_versioned() -> Result {
        let root = std::env::temp_dir().canonicalize()?.join(format!("pm-rpc-{}", std::process::id()));
        Venue::init(&root, &Args::from([("rpc-only","true")]))?;
        assert!(Venue::open(&root)?.rpc_only());
        assert_eq!(Venue::open(&root)?.report()?["rpc_only"], true);
        let path = root.join(POLICY);
        let mut policy = read(&path)?;
        assert_eq!(policy["version"], 2);
        policy.as_object_mut().unwrap().remove("rpc_only");
        record(&path, &policy)?;
        assert!(Venue::open(&root).is_err());
        policy["version"] = json!(1);
        record(&path, &policy)?;
        assert!(!Venue::open(&root)?.rpc_only());
        fs::remove_dir_all(root)
    }
    #[test]
    fn venue_identifier_is_given_once() -> Result {
        use std::os::unix::fs::PermissionsExt;
        let root = dir("identity")?;
        let id = Venue::open(&root)?.report()?["venue_id"].clone();
        assert!(id.as_str().is_some_and(|s| s.starts_with("v-") && s.len() == 18));
        Venue::open(&root)?.identify()?;
        assert_eq!(Venue::open(&root)?.report()?["venue_id"], id);
        // Repeating init keeps the identifier and succeeds only once synced.
        let text = root.to_str().unwrap().to_owned();
        let again = Args::from([("root", text.as_str())]);
        let refuse = |_: &Path| Err(io::Error::other("sync"));
        assert!(Venue::init_with(&root, &again, refuse).is_err());
        let synced = std::cell::Cell::new(false);
        Venue::init_with(&root, &again, |dir| {
            synced.set(dir == root);
            Ok(())
        })?;
        assert!(synced.get());
        assert_eq!(Venue::open(&root)?.report()?["venue_id"], id);
        // A venue from before identifiers opens without one until asked.
        let path = root.join(POLICY);
        let mut policy = read(&path)?;
        policy.as_object_mut().unwrap().remove("venue_id");
        record(&path, &policy)?;
        let report = Venue::open(&root)?.report()?;
        assert!(report["venue_id"].is_null() && report["migration_required"] == true);
        let legacy = fs::read(&path)?;
        let home = root.join(".control");
        let refused = || -> Result {
            assert!(Venue::open(&root)?.identify().is_err());
            assert_eq!(fs::read(&path)?, legacy);
            Ok(())
        };
        // A running daemon or a reservation refuses the migration.
        owner::mkdir(&home)?;
        let daemon = File::open(&home)?;
        daemon.try_lock()?;
        refused()?;
        drop(daemon);
        let held = json!({"kind":"trial","id":"held","class":"attempt","state":"reserved","cpus":1,"memory":0,"disk":0});
        Venue::open(&root)?.put(&held)?;
        refused()?;
        Venue::open(&root)?.remove("trial-held")?;
        // So do an orphan directory and an attempt of uncertain state.
        let attempts = root.join("attempts");
        let made = !attempts.try_exists()?;
        if made {
            owner::mkdir(&attempts)?;
        }
        let orphan = attempts.join("orphan");
        owner::mkdir(&orphan)?;
        refused()?;
        let meta = orphan.metadata()?;
        let unsure = json!({"kind":"ci","id":"orphan","class":"retained","state":"ready","phase":"uncertain","cpus":0,"memory":0,"disk":0,"ino":meta.ino(),"dev":meta.dev()});
        Venue::open(&root)?.put(&unsure)?;
        assert_eq!(Venue::open(&root)?.report()?["unaccounted"], 0);
        refused()?;
        Venue::open(&root)?.remove("ci-orphan")?;
        fs::remove_dir(orphan)?;
        // And a policy others can read, or one with a second name.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        refused()?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        let second = home.join("second");
        fs::hard_link(&path, &second)?;
        refused()?;
        fs::remove_file(second)?;
        // So does an earlier backup of something else, which is kept.
        let backup = home.join(BACKUP);
        fs::write(&backup, b"other")?;
        refused()?;
        assert_eq!(fs::read(&backup)?, b"other");
        // A matching backup must also be private.
        fs::write(&backup, &legacy)?;
        fs::set_permissions(&backup, fs::Permissions::from_mode(0o644))?;
        refused()?;
        fs::remove_file(&backup)?;
        // Interrupted writers leave files behind. Its own does not stop a retry;
        // an unaccounted one does. Neither is deleted.
        let other = root.join(".pending");
        fs::write(&other, b"unrelated")?;
        owner::mkdir(&root.join(IDENTIFY))?;
        let left = root.join(IDENTIFY).join("policy-0000000000000000");
        fs::write(&left, b"")?;
        refused()?;
        assert!(other.try_exists()?);
        fs::remove_file(&other)?;
        Venue::open(&root)?.identify()?;
        assert_eq!(fs::read(&backup)?, legacy);
        assert_eq!(Venue::open(&root)?.report()?["migration_required"], false);
        assert!(left.try_exists()?);
        // The interrupted run's file does not keep the venue from admitting work.
        assert_eq!(Venue::open(&root)?.report()?["unaccounted"], 0);
        Venue::open(&root)?.admit(0, 0, 0)?;
        // Anything an interrupted run could not have left is counted and kept.
        let unaccounted = || -> Result<Value> {
            Ok(Venue::open(&root)?.report()?["unaccounted"].clone())
        };
        let dir = root.join(IDENTIFY);
        let large = dir.join("policy-1111111111111111");
        fs::write(&large, vec![0; LEFTOVER_BYTES as usize + 1])?;
        let named = dir.join("notes");
        fs::write(&named, b"x")?;
        let nested = dir.join("policy-2222222222222222");
        owner::mkdir(&nested)?;
        let link = dir.join("policy-3333333333333333");
        std::os::unix::fs::symlink(&named, &link)?;
        assert_eq!(unaccounted()?, 4);
        assert!(Venue::open(&root)?.admit(0, 0, 0).is_err());
        for path in [&large, &named, &link] {
            assert!(path.symlink_metadata().is_ok());
            fs::remove_file(path)?;
        }
        fs::remove_dir(nested)?;
        for i in 0..LEFTOVERS {
            fs::write(dir.join(format!("policy-{i:016x}")), b"")?;
        }
        assert_eq!(unaccounted()?, 0);
        fs::write(dir.join(format!("policy-{LEFTOVERS:016x}")), b"")?;
        assert_eq!(unaccounted()?, 1);
        fs::remove_dir_all(dir)?;
        let given = Venue::open(&root)?.report()?["venue_id"].clone();
        assert!(given.is_string() && given != id);
        // A backup that cannot be made durable leaves the policy alone.
        record(&path, &policy)?;
        fs::remove_file(&backup)?;
        for failing in [&home, &root] {
            let refuse = |dir: &Path| {
                ensure(dir != failing.as_path(), "sync")?;
                sync(dir)
            };
            assert!(Venue::open(&root)?.identify_with(refuse).is_err());
            assert_eq!(fs::read(&path)?, legacy);
        }
        // A sync that fails after the rename is made good by the retry.
        let refuse = |dir: &Path| {
            // Fail only once the identifier is in place.
            ensure(dir != root.as_path() || fs::read(&path)? == legacy, "sync")?;
            sync(dir)
        };
        assert!(Venue::open(&root)?.identify_with(refuse).is_err());
        let renamed = Venue::open(&root)?.report()?["venue_id"].clone();
        assert!(renamed.is_string());
        let synced = std::cell::Cell::new(false);
        Venue::open(&root)?.identify_with(|dir| {
            synced.set(dir == root);
            Ok(())
        })?;
        assert!(synced.get());
        assert_eq!(Venue::open(&root)?.report()?["venue_id"], renamed);
        assert_eq!(fs::read(&backup)?, legacy);
        for bad in [
            json!(7),
            json!("../x"),
            json!("x"),
            json!("v-zzzzzzzzzzzzzzzz"),
            json!("v-0123456789ABCDEF"),
            json!("v-0123456789abcde"),
            json!("v-0123456789abcdef0"),
            Value::Null,
        ] {
            policy["venue_id"] = bad;
            record(&path, &policy)?;
            assert!(Venue::open(&root).is_err());
        }
        fs::remove_dir_all(root)
    }
    #[test]
    fn custody_and_unaccounted_block_new_work() -> Result {
        let root = dir("orphans")?;
        let v = Venue::open(&root)?;
        assert_eq!(v.report()?["unaccounted"], 0);
        owner::mkdir(&root.join("bases/unknown"))?;
        assert_eq!(v.report()?["unaccounted"], 1);
        assert!(v.admit(0, 0, 0).is_err());
        assert!(v.item("base", "../unknown").is_err());
        assert!(v.item("other", "x").is_err());
        drop(v);
        fs::remove_dir_all(root)
    }
    #[test]
    fn serial_admission_survives_owner_restart() -> Result {
        let root = dir("restart")?;
        let v = Venue::open(&root)?;
        assert!(v.reserve("oversize", u64::MAX, 1, 0).is_err());
        assert!(v.admit(0, 0, u64::MAX).is_err());
        let r = v.report()?;
        let cpu = number(&r, "cpu_slots")?;
        let mem = number(&r, "memory_bytes")?;
        if cpu > 0 && mem > 0 && r["healthy"] == true {
            v.reserve("first", cpu, mem, 0)?;
            drop(v);
            let next = Venue::open(&root)?;
            assert_eq!(next.report()?["available"]["cpus"], 0);
            assert!(next.reserve("second", 1, 1, 0).is_err());
            drop(next);
            Reservation(root.clone(), "first".into()).release()?;
            assert_eq!(Venue::open(&root)?.report()?["reserved"]["memory"], 0);
        } else {
            assert!(v.reserve("first", 1, 1, 0).is_err());
        }
        fs::remove_dir_all(root)
    }
    #[test]
    fn bounded_volume_arguments() {
        assert!(size(&Args::from([("size-mib", "63")]), 0).is_err());
        assert!(size(&Args::from([("size-mib", "18446744073709551615")]), 0).is_err());
        assert_eq!(size(&Args::new(), 64).unwrap(), 64 * MIB);
        assert!(command(&["volume", "rm", "-root", "/", "-root", "/"]).is_err());
    }
}

pub fn ci_sockets(root: &Path) -> Result {
    sockets(&root.join("attempts/ci-000000000000000000000000/vm"), false)
}

// Darwin sockaddr_un.sun_path includes the terminating NUL. Check the
// generated paths even when running the offline gate on another OS.
pub fn sockets(runtime: &Path, retained: bool) -> Result {
    for name in [
        "history.sock",
        "egress.sock",
        "agent.sock",
        "rpc.sock",
        "go.sock",
    ] {
        if retained || name != "history.sock" {
            ensure(
                runtime.join(name).as_os_str().len() < 104,
                "venue path too long for Unix domain sockets",
            )?;
        }
    }
    Ok(())
}

pub fn clone_volume(base: &File, destination: &Path) -> Result {
    ensure(
        base.metadata()?.dev() == destination.metadata()?.dev(),
        "seed and venue must share an APFS volume",
    )
}

#[test]
fn socket_boundaries() {
    let dir = format!("/{}é", "x".repeat(87));
    assert!(sockets(Path::new(&dir), true).is_ok());
    let longer = format!("{dir}a");
    assert!(sockets(Path::new(&longer), true).is_err());
    assert!(sockets(Path::new(&longer), false).is_ok());
    assert!(sockets(Path::new(&format!("{longer}a")), false).is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn distinct_filesystems_refused() -> Result {
    let file = File::open(std::env::current_exe()?)?;
    let here = std::env::current_exe()?;
    clone_volume(&file, here.parent().unwrap())?;
    let other = Path::new("/proc");
    if other.exists() && file.metadata()?.dev() != other.metadata()?.dev() {
        assert_eq!(
            clone_volume(&file, other).unwrap_err().to_string(),
            "seed and venue must share an APFS volume"
        );
    }
    Ok(())
}

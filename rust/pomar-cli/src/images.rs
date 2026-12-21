//! Read selected OCI objects by digest. Load only a newly staged, verified graph.
use super::*;
use pomar_image::{
    file_kind::*, layer::*, pin::ManifestPin, platform::*, root::*, rootfs::*,
    whiteout::ListedEntry,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::Seek,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command, Stdio},
};
use venue::{arg, Args, Venue, MIB};
const META: u64 = 8 * MIB;
const MAX: u64 = 16 * 1024 * MIB;
fn bad() -> io::Error {
    io::Error::other("malformed or unsupported OCI image")
}
fn meta(f: File) -> Result<Value> {
    ensure(f.metadata()?.len() <= META, "OCI metadata too large")?;
    serde_json::from_reader(f.take(META + 1)).map_err(|_| bad())
}
fn array<'a>(v: &'a Value, k: &str) -> Result<&'a [Value]> {
    v[k].as_array().map(Vec::as_slice).ok_or_else(bad)
}
fn platform(v: &Value) -> Result<Platform<'_>> {
    Ok(Platform {
        os: field(v, "os")?,
        architecture: field(v, "architecture")?,
        variant: match v.get("variant") {
            None => "",
            Some(t) => t.as_str().ok_or_else(bad)?,
        },
    })
}
struct Graph<'a> {
    src: &'a Path,
    stage: Option<&'a Path>,
    bytes: u64,
}
impl Graph<'_> {
    fn blob(&mut self, d: &Value) -> Result<File> {
        let pin = field(d, "digest")?;
        ManifestPin::parse(pin).ok_or_else(bad)?;
        let n = d["size"].as_u64().ok_or_else(bad)?;
        ensure(
            n > 0 && n <= MAX - self.bytes && d.get("urls").is_none() && d.get("data").is_none(),
            "invalid or oversized descriptor",
        )?;
        self.bytes += n;
        let rel = Path::new("blobs/sha256").join(&pin[7..]);
        let mut f = owner::input(&self.src.join(&rel))?;
        ensure(f.metadata()?.len() == n, "OCI size mismatch")?;
        if let Some(stage) = self.stage {
            let path = stage.join(&rel);
            if !path.try_exists()? {
                let mut out = File::options()
                    .create_new(true)
                    .write(true)
                    .mode(0o600)
                    .open(&path)?;
                ensure(
                    io::copy(&mut f.take(n + 1), &mut out)? == n,
                    "OCI blob changed",
                )?;
            }
            f = owner::input(&path)?;
        }
        ensure(owner::digest(&mut f)? == pin[7..], "OCI digest mismatch")?;
        f.rewind()?;
        Ok(f)
    }
}
type Listed = BTreeMap<Vec<u8>, String>;
pub(super) fn octal(b: &[u8]) -> Result<u64> {
    let s = std::str::from_utf8(b)
        .map_err(|_| bad())?
        .trim_matches([' ', '\0']);
    u64::from_str_radix(s, 8).map_err(|_| bad())
}
pub(super) fn text(b: &[u8]) -> Result<&str> {
    let end = b.iter().position(|x| *x == 0).unwrap_or(b.len());
    ensure(b[end..].iter().all(|b| *b == 0), "invalid tar field")?;
    std::str::from_utf8(&b[..end]).map_err(|_| bad())
}
fn scan(
    mut r: impl Read,
    listed: &Listed,
    found: &mut Listed,
    remaining: &mut u64,
) -> Result<String> {
    let mut h = Sha256::new();
    let mut buf = [0u8; 32768];
    let mut block = |b: &mut [u8]| -> Result {
        *remaining = remaining.checked_sub(b.len() as u64).ok_or_else(bad)?;
        r.read_exact(b)?;
        h.update(b);
        Ok(())
    };
    let mut current = Listed::new();
    loop {
        let mut b = [0u8; 512];
        block(&mut b)?;
        if b == [0; 512] {
            block(&mut b)?;
            ensure(b == [0; 512], "missing tar terminator")?;
            break;
        }
        let sum = octal(&b[148..156])?;
        b[148..156].fill(b' ');
        ensure(
            b.iter().map(|&c| u64::from(c)).sum::<u64>() == sum,
            "tar checksum mismatch",
        )?;
        let len = octal(&b[124..136])?;
        let prefix = text(&b[345..500])?;
        let mut name = text(&b[..100])?.to_owned();
        if !prefix.is_empty() {
            name = format!("{prefix}/{name}")
        }
        let flag = decoded_file_flag(b[156], name.as_bytes());
        ensure(
            !name.starts_with('/')
                && !name.split('/').any(|p| p == "..")
                && matches!(flag, b'0' | b'1' | b'2' | b'5')
                && (flag == b'0' || len == 0),
            "unsupported tar entry",
        )?;
        let path = name
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect::<Vec<_>>()
            .join("/");
        ensure(!path.is_empty() || flag == b'5', "empty tar path")?;
        let leaf = path.rsplit('/').next().unwrap();
        ensure(
            !matches!(
                leaf,
                ".npmrc" | ".netrc" | ".git-credentials" | "application_default_credentials.json"
            ) && !path.split('/').any(|p| p == ".ssh")
                && ![
                    "/.docker/config.json",
                    "/.aws/credentials",
                    "/.config/gcloud/credentials.db",
                ]
                .iter()
                .any(|tail| format!("/{path}").ends_with(tail)),
            "credential path in image",
        )?;
        let entry = ListedEntry::new(path.as_bytes(), flag, len);
        ensure(entry.refusal().is_none(), "invalid whiteout")?;
        let mut content = None;
        for k in listed.keys() {
            match entry.effect_on(k) {
                FileEffect::Preserve => {}
                FileEffect::HashContents => content = Some(Sha256::new()),
                _ => {
                    found.remove(k);
                    if !leaf.starts_with(".wh.") {
                        current.remove(k);
                    }
                }
            }
        }
        let mut left = len;
        while left > 0 {
            let n = left.min(buf.len() as u64) as usize;
            block(&mut buf[..n])?;
            if let Some(hash) = &mut content {
                hash.update(&buf[..n])
            }
            left -= n as u64;
        }
        if let Some(hash) = content {
            current.insert(path.into_bytes(), format!("{:x}", hash.finalize()));
        }
        block(&mut buf[..((512 - len % 512) % 512) as usize])?;
    }
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        *remaining = remaining.checked_sub(n as u64).ok_or_else(bad)?;
        ensure(buf[..n].iter().all(|&b| b == 0), "trailing tar data")?;
        h.update(&buf[..n]);
    }
    found.append(&mut current);
    Ok(format!("sha256:{:x}", h.finalize()))
}
fn layer(
    f: File,
    enc: LayerEncoding,
    listed: &Listed,
    found: &mut Listed,
    left: &mut u64,
) -> Result<String> {
    if enc == LayerEncoding::Tar {
        return scan(f, listed, found, left);
    }
    let mut child = Command::new("/usr/bin/gzip")
        .arg("-dc")
        .env_clear()
        .stdin(f)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let result = scan(child.stdout.take().unwrap(), listed, found, left);
    if result.is_err() {
        let _ = child.kill();
    }
    ensure(child.wait()?.success(), "invalid gzip stream")?;
    result
}
fn verify(a: &Args, stage: Option<&Path>) -> Result<Value> {
    let src = Path::new(arg(a, "layout")?);
    let pin = ManifestPin::parse(arg(a, "digest")?).ok_or_else(bad)?;
    let mut graph = Graph {
        src,
        stage,
        bytes: 0,
    };
    let layout = meta(owner::input(&src.join("oci-layout"))?)?;
    ensure(
        layout["imageLayoutVersion"] == "1.0.0",
        "unsupported layout version",
    )?;
    let index = meta(owner::input(&src.join("index.json"))?)?;
    let roots = array(&index, "manifests")?;
    ensure(
        index["schemaVersion"] == 2 && roots.len() == 1,
        "expected one OCI root",
    )?;
    let mut desc = roots[0].clone();
    if let Some(path) = stage {
        owner::mkdir(&path.join("blobs"))?;
        owner::mkdir(&path.join("blobs/sha256"))?;
    }
    if root_kind(field(&desc, "mediaType")?) == Some(RootKind::Index) {
        let nested = meta(graph.blob(&desc)?)?;
        let list = array(&nested, "manifests")?;
        ensure(
            nested["schemaVersion"] == 2
                && list.len() == 1
                && classify_platform(Some(&platform(&list[0]["platform"])?)) == PlatformRole::Image,
            "expected a single linux/arm64 descriptor",
        )?;
        desc = list[0].clone();
    }
    ensure(
        root_kind(field(&desc, "mediaType")?) == Some(RootKind::Manifest)
            && pin.refusal(field(&desc, "digest")?).is_none(),
        "manifest pin mismatch",
    )?;
    if let Some(p) = desc.get("platform") {
        ensure(
            classify_platform(Some(&platform(p)?)) == PlatformRole::Image,
            "wrong platform",
        )?
    }
    let man = meta(graph.blob(&desc)?)?;
    ensure(
        man["schemaVersion"] == 2
            && matches!(
                field(&man["config"], "mediaType")?,
                "application/vnd.oci.image.config.v1+json"
                    | "application/vnd.docker.container.image.v1+json"
            ),
        "unsupported configuration",
    )?;
    let cfg = meta(graph.blob(&man["config"])?)?;
    let (platform, refusal) = config_platform(&platform(&cfg)?);
    ensure(refusal.is_none(), "expected linux/arm64")?;
    if !cfg["config"]["Env"].is_null() {
        let env = array(&cfg["config"], "Env")?
            .iter()
            .map(|s| s.as_str().map(String::from).ok_or_else(bad))
            .collect::<Result<Vec<_>>>()?;
        ensure(
            pomar_image::env::config_env(&env).refusals.is_empty(),
            "credential-like image environment",
        )?
    }
    let layers = array(&man, "layers")?;
    let ids = array(&cfg["rootfs"], "diff_ids")?;
    ensure(
        layers.len() <= 256
            && valid_layer_list(field(&cfg["rootfs"], "type")?, ids.len(), layers.len()),
        "invalid layer list",
    )?;
    let listed = if let Some(p) = a.get("files") {
        let f = owner::input(Path::new(p))?;
        ensure(f.metadata()?.len() <= 4 * MIB, "manifest too large")?;
        pomar_image::parse_files_manifest(f, b"")?
    } else {
        Listed::new()
    };
    let mut found = Listed::new();
    let mut left = MAX;
    for (i, d) in layers.iter().enumerate() {
        let enc = layer_encoding(field(d, "mediaType")?).ok_or_else(bad)?;
        let digest = layer(graph.blob(d)?, enc, &listed, &mut found, &mut left)?;
        ensure(
            diff_id_refusal(i, &digest, ids[i].as_str().ok_or_else(bad)?).is_none(),
            "layer diff ID mismatch",
        )?
    }
    ensure(found == listed, "listed files missing or changed")?;
    if let Some(path) = stage {
        let name = arg(a, "name")?;
        let root = json!({"mediaType":desc["mediaType"],"digest":desc["digest"],"size":desc["size"],"platform":{"os":"linux","architecture":"arm64","variant":"v8"},"annotations":{"io.containerd.image.name":name,"org.opencontainers.image.ref.name":name}});
        save(
            &path.join("oci-layout"),
            &json!({"imageLayoutVersion":"1.0.0"}),
        )?;
        save(
            &path.join("index.json"),
            &json!({"schemaVersion":2,"manifests":[root]}),
        )?;
    }
    Ok(
        json!({"verified":true,"manifest":desc["digest"],"platform":platform,"layers":layers.len(),"bytes":graph.bytes,"files":listed.len()}),
    )
}
pub fn check(a: &Args) -> Result<Value> {
    verify(a, None)
}
fn name_id(name: &str) -> Result<String> {
    ensure(
        name.len() <= 255
            && name
                .rsplit('/')
                .next()
                .and_then(|s| s.split_once(':'))
                .is_some_and(|(r, t)| !r.is_empty() && !t.is_empty() && !t.contains(':'))
            && name.split('/').all(|p| !matches!(p, "" | "." | ".."))
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-/:".contains(&c)),
        "expected repository:tag",
    )?;
    Ok(format!("{:x}", Sha256::digest(name.as_bytes())))
}
fn invoke(mut cmd: Command, expected: &str) -> Result<String> {
    let out = cmd
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .output()?;
    ensure(out.status.success(), "pomar-host operation failed")?;
    let s = String::from_utf8(out.stdout).map_err(|_| bad())?;
    ensure(
        response(&s, "arm64_manifest=")? == expected,
        "host manifest mismatch",
    )?;
    Ok(s)
}
fn response<'a>(out: &'a str, prefix: &str) -> Result<&'a str> {
    let mut r = out.lines().filter_map(|s| s.strip_prefix(prefix));
    let value = r.next().ok_or_else(bad)?;
    ensure(r.next().is_none(), "ambiguous host receipt")?;
    Ok(value)
}
pub fn manage(v: &Venue, op: &str, a: &Args) -> Result<Value> {
    let bin = if let Some(p) = a.get("host-bin") {
        PathBuf::from(p)
    } else {
        owner::kit()?.join("pomar-host")
    };
    let m = owner::input(&bin)?.metadata()?;
    ensure(
        m.uid() == pomar_local::effective_uid() && m.mode() & 0o022 == 0 && m.mode() & 0o100 != 0,
        "untrusted host helper",
    )?;
    let mut cmd = Command::new(bin);
    let load = op == "load";
    let name = if load {
        arg(a, "name")?
    } else if let Some(n) = a.get("image") {
        n
    } else {
        let r = v.report()?;
        let mut candidates = r["objects"]
            .as_object()
            .ok_or_else(bad)?
            .values()
            .filter(|x| x["kind"] == "image" && x["state"] == "ready");
        let n = field(candidates.next().ok_or_else(bad)?, "name")?.to_string();
        ensure(
            candidates.next().is_none(),
            "specify -image when multiple images are loaded",
        )?;
        return build_default(v, a, &n);
    };
    let id = name_id(name)?;
    let image = v.object("image", &id)?;
    let store = image.join("store");
    let (kind, disk) = if load {
        let verified = check(a)?;
        (
            "image",
            verified["bytes"]
                .as_u64()
                .ok_or_else(bad)?
                .saturating_mul(3),
        )
    } else {
        ("base", venue::size(a, 4096)?)
    };
    let dir = v.object(kind, &id)?;
    let mut rec = v.begin(kind, &id, disk)?;
    let work = (|| -> Result {
        rec["name"] = json!(name);
        if load {
            let layout = dir.join("layout");
            owner::mkdir(&layout)?;
            owner::mkdir(&store)?;
            let verified = verify(a, Some(&layout))?;
            let digest = field(&verified, "manifest")?;
            cmd.arg("load-image")
                .arg("--store")
                .arg(&store)
                .arg("--layout")
                .arg(&layout)
                .args(["--manifest", digest, "--reference", name]);
            let out = invoke(cmd, digest)?;
            ensure(response(&out, "reference=")? == name, "reference mismatch")?;
            let index = response(&out, "index=")?;
            ManifestPin::parse(index).ok_or_else(bad)?;
            rec["index"] = json!(index);
            rec["manifest"] = json!(digest);
            fs::remove_dir_all(layout)?;
        } else {
            let item = v.item("image", &id)?;
            ensure(
                item["name"] == name && item["state"] == "ready",
                "image unavailable",
            )?;
            owner::private(&store)?;
            let index = field(&item, "index")?;
            let manifest = field(&item, "manifest")?;
            ManifestPin::parse(index).ok_or_else(bad)?;
            ManifestPin::parse(manifest).ok_or_else(bad)?;
            let out = dir.join("base.img");
            cmd.arg("build-base")
                .arg("--store")
                .arg(&store)
                .args(["--image", name, "--image-digest", index, "--out"])
                .arg(&out)
                .arg("--size-bytes")
                .arg(disk.to_string());
            invoke(cmd, manifest)?;
            let mut f = owner::input(&out)?;
            let m = f.metadata()?;
            ensure(
                m.nlink() == 1
                    && m.uid() == pomar_local::effective_uid()
                    && m.len() > 0
                    && m.len() <= disk,
                "invalid base output",
            )?;
            f.set_permissions(fs::Permissions::from_mode(0o400))?;
            f.sync_all()?;
            rec["baseSHA256"] = json!(owner::digest(&mut f)?);
            rec["path"] = json!(out);
            rec["manifest"] = json!(manifest);
        }
        rec["disk"] = json!(0);
        Ok(())
    })();
    if let Err(e) = work {
        v.abort(&rec)?;
        return Err(e);
    }
    v.finish(rec)
}
fn build_default<'a>(v: &Venue, a: &Args<'a>, name: &str) -> Result<Value> {
    let mut selected = a.clone();
    selected.insert("image", name);
    manage(v, "build", &selected)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tar(name: &str) -> Vec<u8> {
        let mut b = vec![0; 2048];
        b[..name.len()].copy_from_slice(name.as_bytes());
        b[124..136].copy_from_slice(b"00000000003\0");
        b[156] = b'0';
        b[148..156].fill(32);
        let sum = b[..512].iter().map(|c| *c as usize).sum::<usize>();
        b[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        b[512..515].copy_from_slice(b"abc");
        b
    }
    #[test]
    fn scan_content_and_refuse_unsafe_entries() -> Result {
        let listed = Listed::from([(b"file".to_vec(), format!("{:x}", Sha256::digest(b"abc")))]);
        let mut got = Listed::new();
        let mut left = 2048;
        let b = tar("./file");
        assert_eq!(
            scan(b.as_slice(), &listed, &mut got, &mut left)?,
            format!("sha256:{:x}", Sha256::digest(&b))
        );
        assert_eq!(got, listed);
        assert_eq!(left, 0);
        for name in [
            "../foo",
            "root/.ssh/config",
            ".netrc",
            ".aws/credentials",
            "home/user/.aws/./credentials",
            "root/.config/gcloud/credentials.db",
            "application_default_credentials.json",
            "home/.docker/config.json",
            "tmp/.wh.foo",
        ] {
            let mut quota = 4096;
            assert!(scan(tar(name).as_slice(), &listed, &mut got, &mut quota).is_err());
        }
        assert!(scan(b.as_slice(), &listed, &mut got, &mut left).is_err());
        Ok(())
    }
    #[test]
    fn check_layout_pin_contents_and_stage() -> Result {
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("image-test-{}", std::process::id()));
        owner::mkdir(&root)?;
        let blobs = root.join("blobs/sha256");
        fs::create_dir_all(&blobs)?;
        let blob = |data: &[u8], ty: &str| -> Result<Value> {
            let hash = format!("{:x}", Sha256::digest(data));
            fs::write(blobs.join(&hash), data)?;
            Ok(
                json!({"digest":format!("sha256:{hash}"),"size":data.len(),"mediaType":format!("application/vnd.oci.image.{ty}")}),
            )
        };
        let l = blob(&tar("file"), "layer.v1.tar")?;
        let cfg=blob(json!({"architecture":"arm64","os":"linux","rootfs":{"type":"layers","diff_ids":[l["digest"]]}}).to_string().as_bytes(),"config.v1+json")?;
        let man = blob(
            json!({"schemaVersion":2,"layers":[l],"config":cfg})
                .to_string()
                .as_bytes(),
            "manifest.v1+json",
        )?;
        save(
            &root.join("oci-layout"),
            &json!({"imageLayoutVersion":"1.0.0"}),
        )?;
        save(
            &root.join("index.json"),
            &json!({"schemaVersion":2,"manifests":[man]}),
        )?;
        let files = root.join("files");
        fs::write(&files, format!("{:x}  /file\n", Sha256::digest(b"abc")))?;
        let mut a = Args::from([
            ("layout", root.to_str().unwrap()),
            ("digest", field(&man, "digest")?),
            ("name", "demo:v1"),
            ("files", files.to_str().unwrap()),
        ]);
        assert_eq!(check(&a)?["files"], 1);
        let stage = root.join("copy");
        owner::mkdir(&stage)?;
        verify(&a, Some(&stage))?;
        a.insert("digest", field(&cfg, "digest")?);
        assert!(check(&a).is_err());
        a.insert("digest", field(&man, "digest")?);
        fs::write(blobs.join(&field(&l, "digest")?[7..]), tar("evil"))?;
        assert!(check(&a).is_err());
        a.insert("layout", stage.to_str().unwrap());
        check(&a)?;
        fs::remove_dir_all(root)
    }
    #[test]
    fn helper_contract() {
        assert!(name_id("../x:y").is_err());
        assert!(name_id("demo").is_err());
        assert!(response("index=x\nindex=y", "index=").is_err());
        assert_eq!(
            response("index=x\narm64_manifest=d", "index=").unwrap(),
            "x"
        );
    }
}

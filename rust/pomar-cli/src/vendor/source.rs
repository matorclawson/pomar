//! Online resolution is explicit. No guest or boot path calls this module.
use super::*;
use std::process::{Command, Stdio};

const CLAUDE: &str = "https://downloads.claude.ai/claude-code-releases";
const AGY:&str="https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/linux_arm64.json";
const MAX_META: u64 = 4 << 20;

pub(super) fn download(url: &str, max: u64, mut out: impl Write) -> Result {
    // Pin the tool, disable curlrc and keep vendor credentials out of its environment.
    let mut cmd = Command::new("/usr/bin/curl");
    cmd.env_clear().args([
        "-q",
        "--fail",
        "--silent",
        "--location",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--max-redirs",
        "5",
        "--connect-timeout",
        "20",
        "--max-time",
        "600",
        "--retry",
        "0",
        "--user-agent",
        "pomar-harness/1",
        "--url",
        url,
    ]);
    for var in [
        "https_proxy",
        "HTTPS_PROXY",
        "no_proxy",
        "NO_PROXY",
        "SSL_CERT_FILE",
    ] {
        if let Some(value) = std::env::var_os(var) {
            cmd.env(var, value);
        }
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let result = io::copy(&mut child.stdout.take().unwrap().take(max + 1), &mut out);
    if !result.as_ref().is_ok_and(|n| (1..=max).contains(n)) {
        let _ = child.kill();
    }
    let status = child.wait()?;
    ensure(
        status.success() && (1..=max).contains(&result?),
        "HTTPS download failed or exceeded limit",
    )
}

fn metadata(url: &str) -> Result<Value> {
    let mut b = vec![];
    download(url, MAX_META, &mut b)?;
    serde_json::from_slice(&b).map_err(|_| io::Error::other("invalid vendor metadata"))
}

fn github(
    agent: &str,
    requested: &str,
    repo: &str,
    prefix: &str,
    asset: &str,
    release: Value,
) -> Result<Value> {
    let tag = field(&release, "tag_name")?;
    let version = tag.strip_prefix(prefix).unwrap_or("");
    ensure(
        valid_version(version)
            && (requested == "latest" || requested == version)
            && release["draft"] == false
            && release["prerelease"] == false,
        "unexpected or unstable release",
    )?;
    let url = format!("https://github.com/{repo}/releases/download/{tag}/{asset}");
    let mut items = release["assets"]
        .as_array()
        .ok_or_else(bad)?
        .iter()
        .filter(|v| v["name"] == asset);
    let selected = items.next().ok_or_else(bad)?;
    ensure(
        items.next().is_none()
            && selected["browser_download_url"] == url
            && selected["state"] == "uploaded",
        "unexpected release asset",
    )?;
    let hash = field(selected, "digest")?
        .strip_prefix("sha256:")
        .ok_or_else(bad)?;
    ensure(
        hex_digest(hash, 64) && matches!(selected["size"].as_u64(), Some(1..=MAX)),
        "missing release checksum or invalid size",
    )?;
    Ok(
        json!({"agent":agent,"version":version,"platform":PLATFORM,"url":url,"sha256":hash,"size":selected["size"]}),
    )
}
fn google(v: Value) -> Result<Value> {
    let version = field(&v, "version")?;
    let url = field(&v, "url")?;
    let build = url
        .strip_prefix(&format!(
            "https://storage.googleapis.com/antigravity-public/antigravity-cli/{version}-"
        ))
        .and_then(|s| s.strip_suffix("/linux-arm/cli_linux_arm64.tar.gz"))
        .ok_or_else(bad)?;
    ensure(
        valid_version(version)
            && !build.is_empty()
            && build.bytes().all(|x| x.is_ascii_digit())
            && hex_digest(field(&v, "sha512")?, 128),
        "invalid Google Linux ARM64 release",
    )?;
    Ok(json!({"agent":"agy","version":version,"platform":PLATFORM,"url":url,"sha512":v["sha512"]}))
}
fn anthropic(version: &str, v: Value) -> Result<Value> {
    let arm = &v["platforms"]["linux-arm64"];
    ensure(
        v["version"] == version
            && arm["binary"] == "claude"
            && hex_digest(field(arm, "checksum")?, 64)
            && matches!(arm["size"].as_u64(), Some(1..=MAX)),
        "invalid Claude Linux ARM64 release",
    )?;
    Ok(
        json!({"agent":"claude","version":version,"platform":PLATFORM,"url":format!("{CLAUDE}/{version}/linux-arm64/claude"),"sha256":arm["checksum"],"size":arm["size"]}),
    )
}
pub(super) fn resolve(agent: &str, requested: &str) -> Result<Value> {
    ensure(
        requested == "latest" || valid_version(requested),
        "expected latest or numeric X.Y.Z",
    )?;
    match agent {
        "agy" if requested == "latest" => google(metadata(AGY)?),
        "claude" => {
            let mut b = vec![];
            let version = if requested == "latest" {
                download(&format!("{CLAUDE}/latest"), 64, &mut b)?;
                std::str::from_utf8(&b).map_err(|_| bad())?.trim()
            } else {
                requested
            };
            ensure(valid_version(version), "unexpected Claude version")?;
            anthropic(
                version,
                metadata(&format!("{CLAUDE}/{version}/manifest.json"))?,
            )
        }
        "agy" | "codex" => {
            let (repo, prefix, asset) = if agent == "agy" {
                (
                    "google-antigravity/antigravity-cli",
                    "",
                    "agy_cli_linux_arm64.tar.gz",
                )
            } else {
                (
                    "openai/codex",
                    "rust-v",
                    "codex-aarch64-unknown-linux-musl.tar.gz",
                )
            };
            let suffix = if requested == "latest" {
                "latest".to_owned()
            } else {
                format!("tags/{prefix}{requested}")
            };
            let release = metadata(&format!(
                "https://api.github.com/repos/{repo}/releases/{suffix}"
            ))?;
            github(agent, requested, repo, prefix, asset, release)
        }
        _ => Err(bad()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_fences() {
        let item = json!({"name":"asset","digest":format!("sha256:{}","a".repeat(64)),"size":10,"state":"uploaded","browser_download_url":"https://github.com/r/releases/download/rust-v1.2.3/asset"});
        let ok = json!({"tag_name":"rust-v1.2.3","draft":false,"prerelease":false,"assets":[item]});
        let parse = |v| github("codex", "1.2.3", "r", "rust-v", "asset", v);
        assert!(parse(ok.clone()).is_ok());
        for (k, x) in [
            ("tag_name", json!("rust-v1.2.4")),
            ("prerelease", json!(true)),
            ("assets", json!([item, item])),
        ] {
            let mut v = ok.clone();
            v[k] = x;
            assert!(parse(v).is_err());
        }
        let mut v = ok;
        v["assets"][0]["digest"] = Value::Null;
        assert!(parse(v).is_err());
    }
    #[test]
    fn target_is_guest() {
        let mut agy = json!({"version":"1.6.1","url":"https://storage.googleapis.com/antigravity-public/antigravity-cli/1.6.1-123/linux-arm/cli_linux_arm64.tar.gz","sha512":"f".repeat(128)});
        assert!(google(agy.clone()).is_ok());
        agy["url"] = json!("https://example.com/cli_linux_arm64.tar.gz");
        assert!(google(agy).is_err());
        let mac = json!({"binary":"claude","checksum":"1".repeat(64),"size":10});
        assert!(anthropic(
            "1.0.0",
            json!({"version":"1.0.0","platforms":{"darwin-arm64":mac}})
        )
        .is_err());
    }
}

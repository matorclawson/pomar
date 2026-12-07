//! Runs contracts/v1/local/dial.json.

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;

use pomar_local::{dial, effective_uid};
use serde_json::Value;

const CONTRACT: &str = include_str!("../../../contracts/v1/local/dial.json");

fn mode(text: &str) -> u32 {
    u32::from_str_radix(text, 8).expect("an octal mode")
}

#[test]
fn dial_cases() {
    let contract: Value = serde_json::from_str(CONTRACT).expect("the contract is JSON");
    let cases = contract["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    for (index, case) in cases.iter().enumerate() {
        let name = case["name"].as_str().expect("a name");
        // short, so the socket's path fits its limit
        let root: PathBuf = std::env::temp_dir()
            .join(format!("pl{}-{index}", std::process::id()))
            .canonicalize_or_self();
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("a directory");
        let dir = root.join("d");
        fs::create_dir(&dir).expect("a directory");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("a mode");
        let mut path = dir.join("s");
        let socket = &case["socket"];
        let kind = socket["kind"].as_str().expect("a kind");
        let socket_mode = mode(socket["mode"].as_str().expect("a mode"));
        let target = if kind == "link" {
            dir.join("t")
        } else {
            path.clone()
        };
        let mut listener = None;
        match kind {
            "socket" | "link" => {
                let bound = UnixListener::bind(&target).expect("a socket");
                fs::set_permissions(&target, fs::Permissions::from_mode(socket_mode))
                    .expect("a mode");
                if socket["listening"].as_bool().expect("a flag") {
                    listener = Some(bound);
                } // else dropped: the file stays and nobody listens
                if kind == "link" {
                    symlink(&target, &path).expect("a link");
                }
            }
            "file" => {
                fs::write(&path, b"").expect("a file");
                fs::set_permissions(&path, fs::Permissions::from_mode(socket_mode))
                    .expect("a mode");
            }
            "missing" => {}
            other => panic!("{name}: no socket kind {other}"),
        }
        fs::set_permissions(
            &dir,
            fs::Permissions::from_mode(mode(case["parent"]["mode"].as_str().expect("a mode"))),
        )
        .expect("a mode");
        if case["parent"]["link"].as_bool().expect("a flag") {
            let linked = root.join("l");
            symlink(&dir, &linked).expect("a link");
            path = linked.join("s");
        }
        let uid = match case["uid"].as_str().expect("a user") {
            "self" => effective_uid(),
            "other" => effective_uid() + 1,
            other => panic!("{name}: no user {other}"),
        };
        let got = match dial(&path, uid) {
            Ok(_) => "ok",
            Err(error) => error.code(),
        };
        assert_eq!(got, case["want"].as_str().expect("a want"), "{name}");
        drop(listener);
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
        let _ = fs::remove_dir_all(&root);
    }
}

trait CanonicalizeOrSelf {
    fn canonicalize_or_self(self) -> PathBuf;
}

impl CanonicalizeOrSelf for PathBuf {
    fn canonicalize_or_self(self) -> PathBuf {
        // the temporary directory may be reached through a link
        match self.parent().and_then(|parent| parent.canonicalize().ok()) {
            Some(parent) => parent.join(self.file_name().unwrap_or_default()),
            None => self,
        }
    }
}

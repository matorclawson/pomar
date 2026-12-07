//! Offline store cross-open fixture. The live session service owns capture.
use pomar_contract::session_log::{read_page, valid_id, PageError};
use serde_json::{json, Value};
use std::fs::{DirBuilder, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

fn record(root: &Path, id: &str) -> io::Result<()> {
    const MAX_FIXTURE_BYTES: u64 = 1 << 20;
    let mut bytes = Vec::new();
    io::stdin()
        .take(MAX_FIXTURE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if !valid_id(id) || bytes.len() as u64 > MAX_FIXTURE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid fixture log",
        ));
    }
    let logs = root.join("logs");
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&logs)?;
    let mut log = OpenOptions::new()
        .mode(0o600)
        .write(true)
        .create_new(true)
        .open(logs.join(format!("{id}.log")))?;
    log.write_all(&bytes)?;
    log.sync_all()
}

fn page(root: &Path, id: &str, from: &str, limit: &str) -> io::Result<Value> {
    Ok(match read_page(root, id, from, limit) {
        Ok(page) => json!({
            "status": "ok",
            "data": {
                "bytes": page.bytes,
                "from": page.from,
                "size": page.size,
                "truncated": page.truncated,
            }
        }),
        Err(PageError::Usage) => json!({"status": "error", "code": "invalid_request"}),
        Err(PageError::NotFound) => json!({"status": "error", "code": "not_found"}),
        Err(PageError::Internal(error)) => return Err(error),
    })
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [op, root, id] if op == "record" => record(Path::new(root), id),
        [op, root, id, from, limit] if op == "page" => {
            println!("{}", page(Path::new(root), id, from, limit)?);
            Ok(())
        }
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid fixture operation",
        )),
    }
}

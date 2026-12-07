//! Immutable-ID reads of the raw log files written by sessiond.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

const MAX_PAGE_BYTES: i64 = 1 << 20;

#[derive(Debug, PartialEq, Eq)]
pub struct Page {
    pub bytes: Vec<u8>,
    pub from: u64,
    pub size: u64,
    pub truncated: bool,
}

#[derive(Debug)]
pub enum PageError {
    Usage,
    NotFound,
    Internal(io::Error),
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Reads one page from an explicitly supplied sessiond root.
///
/// Empty query values use the defaults, just like omitted values. Session
/// names are resolved by the live service. This reader accepts immutable IDs.
pub fn read_page(root: &Path, id: &str, from: &str, limit: &str) -> Result<Page, PageError> {
    if !valid_id(id) {
        return Err(PageError::Usage);
    }
    let from = query_value(from, 0, 0)? as u64;
    let limit = query_value(limit, MAX_PAGE_BYTES, 1)?.min(MAX_PAGE_BYTES) as u64;
    let mut log =
        File::open(root.join("logs").join(format!("{id}.log"))).map_err(|_| PageError::NotFound)?;
    let size = log.metadata().map_err(PageError::Internal)?.len();
    let from = from.min(size);
    let count = limit.min(size - from);
    let mut bytes = Vec::with_capacity(count as usize);

    if count != 0 {
        log.seek(SeekFrom::Start(from))
            .map_err(PageError::Internal)?;
        log.take(count)
            .read_to_end(&mut bytes)
            .map_err(PageError::Internal)?;
        // Go serves the stat-sized page, zero-filled at EOF if the file
        // shrinks between stat and read.
        bytes.resize(count as usize, 0);
    }

    Ok(Page {
        bytes,
        from,
        size,
        truncated: from + count < size,
    })
}

fn query_value(value: &str, default: i64, minimum: i64) -> Result<i64, PageError> {
    if value.is_empty() {
        return Ok(default);
    }
    let value = value.parse::<i64>().map_err(|_| PageError::Usage)?;
    if value < minimum {
        return Err(PageError::Usage);
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    const ID: &str = "0123456789abcdef0123456789abcdef";

    struct Root(PathBuf);

    impl Root {
        fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("pomar-session-log-{}-{nonce}", std::process::id()));
            fs::create_dir(&path).unwrap();
            let root = Self(path);
            fs::create_dir(root.0.join("logs")).unwrap();
            root
        }

        fn write(&self, bytes: &[u8]) {
            fs::write(self.0.join("logs").join(format!("{ID}.log")), bytes).unwrap();
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn pages_raw_log_bytes_and_clamps_past_eof() {
        let root = Root::new();
        root.write(&[0, b'A', 255, b'B', 127, b'C']);
        assert_eq!(
            read_page(&root.0, ID, "2", "3").unwrap(),
            Page {
                bytes: vec![255, b'B', 127],
                from: 2,
                size: 6,
                truncated: true
            }
        );
        assert_eq!(
            read_page(&root.0, ID, "100", "").unwrap(),
            Page {
                bytes: vec![],
                from: 6,
                size: 6,
                truncated: false
            }
        );
    }

    #[test]
    fn caps_pages_and_preserves_the_tail() {
        const PAGE_CAP: usize = 1 << 20;
        let root = Root::new();
        let mut data: Vec<u8> = (0..PAGE_CAP).map(|offset| offset as u8).collect();
        data.push(0xa5);
        root.write(&data);

        for (from, limit, start, end, truncated) in [
            ("", "", 0, PAGE_CAP, true),
            ("0", "1048576", 0, PAGE_CAP, true),
            ("0", "9223372036854775807", 0, PAGE_CAP, true),
            ("1048576", "10", PAGE_CAP, PAGE_CAP + 1, false),
            ("1048577", "10", PAGE_CAP + 1, PAGE_CAP + 1, false),
        ] {
            let page = read_page(&root.0, ID, from, limit).unwrap();
            assert_eq!(
                page.bytes.len(),
                end - start,
                "from={from:?} limit={limit:?}"
            );
            assert!(
                page.bytes == data[start..end],
                "from={from:?} limit={limit:?}"
            );
            assert_eq!(page.from, start as u64);
            assert_eq!(page.size, data.len() as u64);
            assert_eq!(page.truncated, truncated);
        }
    }

    #[test]
    fn refuses_malformed_input_before_opening_the_file() {
        let root = Root::new();
        for (id, from, limit) in [
            ("../logs/other", "", ""),
            ("0123456789ABCDEF0123456789abcdef", "", ""),
            (ID, "-1", ""),
            (ID, "9223372036854775808", ""),
            (ID, "", "0"),
        ] {
            assert!(matches!(
                read_page(&root.0, id, from, limit),
                Err(PageError::Usage)
            ));
        }
        assert!(matches!(
            read_page(&root.0, ID, "", ""),
            Err(PageError::NotFound)
        ));
    }
}

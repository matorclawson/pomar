//! Export only a single job-owned leaf relative to a trusted directory FD.
use super::*;
use std::{ffi::CString, io::Seek, os::fd::FromRawFd};
pub fn export(root: &File, name: &str, max: u64, uid: u32, out: &mut impl Write) -> io::Result<()> {
    if !(1..=1 << 30).contains(&max)
        || name.len() > 128
        || !name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        || name.contains("..")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
    {
        return Err(io::Error::other("invalid artifact bounds"));
    }
    let leaf = CString::new(name)?;
    let open = |flags| {
        // SAFETY: valid dirfd and C leaf. No create flags. Owned on success.
        let fd = unsafe {
            libc::openat(
                root.as_raw_fd(),
                leaf.as_ptr(),
                flags | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { File::from_raw_fd(fd) })
    };
    let identity = |f: &File| {
        use std::os::unix::fs::MetadataExt;
        let m = f.metadata()?;
        if !m.is_file() || m.uid() != uid || m.nlink() != 1 || m.len() > max {
            return Err(io::Error::other("invalid artifact"));
        }
        Ok((
            m.dev(),
            m.ino(),
            m.len(),
            m.mtime(),
            m.mtime_nsec(),
            m.ctime(),
            m.ctime_nsec(),
        ))
    };
    let pinned = open(libc::O_PATH)?;
    let before = identity(&pinned)?;
    // Reopen the pinned inode through the trusted guest procfs. A swapped
    // directory entry cannot cause a device or FIFO to be opened here.
    let mut file = File::open(format!("/proc/self/fd/{}", pinned.as_raw_fd()))?;
    let check = |f: &File| -> io::Result<()> {
        if identity(f)? != before || identity(&open(libc::O_PATH)?)? != before {
            return Err(io::Error::other("artifact changed"));
        }
        Ok(())
    };
    check(&file)?;
    let size = before.2;
    let digest = sha::scan(&file, size, io::sink())?;
    check(&file)?;
    file.rewind()?;
    writeln!(out, "POMAR_ARTIFACT_V1 {name} {size} {digest}")?;
    check(&file)?;
    if sha::scan(&file, size, &mut *out)? != digest {
        return Err(io::Error::other("checksum changed"));
    }
    check(&file)?;
    out.write_all(b"\nPOMAR_ARTIFACT_END\n")
}

#[test]
fn mutation_before_footer() -> io::Result<()> {
    use std::fs;
    struct Swap(std::path::PathBuf, Vec<u8>);
    impl Write for Swap {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.1.extend(b);
            if b == b"abc" {
                fs::rename(self.0.join("new"), self.0.join("old"))?;
            }
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let dir = std::env::temp_dir().join(format!("pomar-test-{}", std::process::id()));
    fs::create_dir(&dir)?;
    for name in ["new", "old"] {
        fs::write(dir.join(name), "abc")?
    }
    let mut w = Swap(dir.clone(), vec![]);
    let result = export(
        &File::open(&dir)?,
        "old",
        3,
        unsafe { libc::geteuid() },
        &mut w,
    );
    fs::remove_dir_all(dir)?;
    assert!(result.is_err() && w.1.ends_with(b"abc"));
    Ok(())
}

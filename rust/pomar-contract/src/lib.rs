//! Host-only TCP publication policy, corresponding to internal/portpolicy.
pub fn valid_ports(mode: &str, ports: &[(u16, u16)]) -> bool {
    mode == "host-only"
        && (1..=8).contains(&ports.len())
        && ports.iter().enumerate().all(|(index, &(host, guest))| {
            host >= 1024 && guest != 0 && !ports[..index].iter().any(|&(prior, _)| prior == host)
        })
}

/// Validate the declarative disk specification before any host filesystem access.
pub fn valid_disk(name: &str, path: &str, destination: &str, bytes: i64) -> bool {
    fn canonical_absolute(path: &str) -> bool {
        path == "/"
            || (path.starts_with('/')
                && !path.contains(['\0', '\r', '\n'])
                && path[1..].split('/').all(|s| !matches!(s, "" | "." | "..")))
    }
    const PROTECTED: &[&str] = &[
        "proc", "sys", "dev", "run", "tmp", "pomar", "work", "bin", "sbin", "usr", "etc", "lib",
        "lib64", "boot",
    ];
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && bytes >= 64 << 20
        && bytes % 4096 == 0
        && canonical_absolute(path)
        && canonical_absolute(destination)
        && destination != "/"
        && !PROTECTED.contains(&destination[1..].split('/').next().unwrap_or(""))
}

/// The override replaces the image command while preserving the entrypoint.
pub fn image_arguments(
    mut entrypoint: Vec<String>,
    command: Vec<String>,
    replacement: Vec<String>,
) -> Vec<String> {
    entrypoint.extend(if replacement.is_empty() {
        command
    } else {
        replacement
    });
    entrypoint
}

pub mod project;

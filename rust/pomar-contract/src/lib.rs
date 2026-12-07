//! Rust implementations of Pomar contract behavior.

pub mod session_log;

/// Host-only TCP publication policy, corresponding to internal/portpolicy.
pub fn valid_ports(mode: &str, ports: &[(u16, u16)]) -> bool {
    mode == "host-only"
        && (1..=8).contains(&ports.len())
        && ports.iter().enumerate().all(|(index, &(host, guest))| {
            host >= 1024 && guest != 0 && !ports[..index].iter().any(|&(prior, _)| prior == host)
        })
}

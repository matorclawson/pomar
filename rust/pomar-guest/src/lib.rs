//! Literal loopback listener validation, before opening a guest shim socket.
use std::net::IpAddr;

pub fn valid_listen_address(address: &str) -> bool {
    let pair = if let Some(bracketed) = address.strip_prefix('[') {
        bracketed.split_once("]:")
    } else {
        address.split_once(':')
    };
    let Some((host, port)) = pair else {
        return false;
    };
    if port.is_empty()
        || port.len() > 5
        || !port.bytes().all(|b| b.is_ascii_digit())
        || port.parse::<u16>().is_err()
    {
        return false;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_loopback(),
        Ok(IpAddr::V6(ip)) => {
            ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|ipv4| ipv4.is_loopback())
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn frozen_addresses() {
        let cases: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../contracts/v1/cases/shim-address.json"
        ))
        .unwrap();
        for c in cases {
            let address = c["address"].as_str().unwrap();
            assert_eq!(
                super::valid_listen_address(address),
                c["accepted"].as_bool().unwrap(),
                "{address}"
            );
        }
    }
}

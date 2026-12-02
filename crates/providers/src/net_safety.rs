//! SSRF / address-safety helpers shared by every outbound fetcher.
//!
//! This is the one implementation of the private/reserved address policy:
//! literal-IP checks, hostname resolution, and the v4-in-v6 decoders. Callers
//! with their own URL-shape rules (e.g. subtitle-provider download links) use
//! [`is_blocked_ip`] directly; callers fetching a configured URL use
//! [`check_ssrf_safe`].

/// True when `ip` is a private / loopback / link-local / reserved address
/// that an outbound request must never reach (SSRF guard).
pub fn is_blocked_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || o[0] == 0 // 0.0.0.0/8 "this network"
                || (o[0] == 100 && (64..=127).contains(&o[1])) // 100.64.0.0/10 CGNAT
                || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0.0/24
                || (o[0] == 198 && (18..=19).contains(&o[1])) // 198.18.0.0/15
                || o[0] >= 240 // 240.0.0.0/4 reserved
        }
        std::net::IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || v6.is_unique_local()
                || (v6.segments()[0] & 0xffc0) == 0xfe80 // fe80::/10
                || (v6.segments()[0] == 0x2001 && v6.segments()[1] == 0x0db8) // 2001:db8::/32
                || embedded_ipv4(v6)
                    .is_some_and(|v4| is_blocked_ip(std::net::IpAddr::V4(v4)))
        }
    }
}

/// The IPv4 address embedded in a v6 address, if any: IPv4-mapped /
/// IPv4-compatible (delegated to the std method), 6to4 (`2002::/16`), and
/// NAT64 (`64:ff9b::/96`).
fn embedded_ipv4(v6: std::net::Ipv6Addr) -> Option<std::net::Ipv4Addr> {
    let seg = v6.segments();
    if seg[0] == 0x2002 {
        return Some(std::net::Ipv4Addr::new(
            (seg[1] >> 8) as u8,
            (seg[1] & 0xff) as u8,
            (seg[2] >> 8) as u8,
            (seg[2] & 0xff) as u8,
        ));
    }
    if seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2..6].iter().all(|w| *w == 0) {
        return Some(std::net::Ipv4Addr::new(
            (seg[6] >> 8) as u8,
            (seg[6] & 0xff) as u8,
            (seg[7] >> 8) as u8,
            (seg[7] & 0xff) as u8,
        ));
    }
    v6.to_ipv4()
}

/// Resolve the URL's host and reject it when any resolved address is
/// blocked. Literal-IP URLs resolve to themselves; hostnames resolve via
/// the system resolver. `Err` when the host cannot be resolved or is blocked.
pub async fn check_ssrf_safe(url: &reqwest::Url) -> Result<(), String> {
    let host = url.host_str().ok_or_else(|| "URL has no host".to_owned())?;

    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        return if is_blocked_ip(ip) {
            Err(format!("target {host} is a private/loopback address"))
        } else {
            Ok(())
        };
    }

    let addresses = tokio::net::lookup_host((host, url.port_or_known_default().unwrap_or(80)))
        .await
        .map_err(|e| format!("host {host} could not be resolved: {e}"))?;
    let mut any_public = false;
    for addr in addresses {
        if is_blocked_ip(addr.ip()) {
            return Err(format!(
                "target {host} resolves to a private/loopback address"
            ));
        }
        any_public = true;
    }
    if any_public {
        Ok(())
    } else {
        Err(format!("host {host} resolved to no addresses"))
    }
}

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use reqwest::header::{HeaderMap, AUTHORIZATION, COOKIE, PROXY_AUTHORIZATION, REFERER};
use reqwest::{redirect::Policy, Client};
use url::Url;

pub(super) const MAX_REDIRECTS: usize = 5;
pub(super) const METADATA_TOTAL_TIMEOUT: Duration = Duration::from_secs(20);
pub(super) const MEDIA_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
pub(super) const MEDIA_READ_TIMEOUT: Duration = Duration::from_secs(30);
const USER_AGENT: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub fn default_max_metadata_bytes() -> usize {
    std::env::var("PROTUBE_MAX_METADATA_BYTES")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(8 * 1024 * 1024) // 8 MiB
        .clamp(16 * 1024, 64 * 1024 * 1024)
}

#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientKind {
    Metadata,
    Media {
        connect_timeout: Duration,
        read_timeout: Duration,
    },
}

pub fn is_restricted_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_restricted_ipv4(*v4),
        IpAddr::V6(v6) => is_restricted_ipv6(*v6),
    }
}

fn is_restricted_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback() // 127.0.0.0/8
        || ip.is_private() // 10/8, 172.16/12, 192.168/16
        || ip.is_link_local() // 169.254/16
        || ip.is_broadcast() // 255.255.255.255
        || ip.is_multicast() // 224.0.0.0/4
        || ip.is_unspecified() // 0.0.0.0/8
        || o[0] == 0 // "this network" 0.0.0.0/8
        || (o[0] == 100 && (o[1] & 0b1100_0000) == 64) // 100.64.0.0/10 CGNAT
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0.0/24 IETF protocol
        || (o[0] == 192 && o[1] == 0 && o[2] == 2) // 192.0.2.0/24 TEST-NET-1
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19)) // 198.18.0.0/15 benchmarking
        || (o[0] == 198 && o[1] == 51 && o[2] == 100) // 198.51.100.0/24 TEST-NET-2
        || (o[0] == 203 && o[1] == 0 && o[2] == 113) // 203.0.113.0/24 TEST-NET-3
        || o[0] >= 240 // 240.0.0.0/4 reserved
}

fn is_restricted_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_restricted_ipv4(mapped);
    }
    if let Some(compat) = ip.to_ipv4() {
        // Check IPv4-compatible ::w.x.y.z (only non-zero if embedded)
        if !ip.is_loopback() && !ip.is_unspecified() && ip.segments()[..6] == [0, 0, 0, 0, 0, 0] {
            return is_restricted_ipv4(compat);
        }
    }
    let seg = ip.segments();
    ip.is_loopback() // ::1
        || ip.is_unspecified() // ::
        || ip.is_multicast() // ff00::/8
        || (seg[0] & 0xfe00) == 0xfc00 // fc00::/7 Unique Local
        || (seg[0] & 0xffc0) == 0xfe80 // fe80::/10 Link-local
        || (seg[0] & 0xffc0) == 0xfec0 // fec0::/10 Deprecated site-local
        || (seg[0] == 0x2001 && seg[1] == 0x0db8) // 2001:db8::/32 documentation
}

pub fn normalize_host(host: &str) -> String {
    let stripped = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    stripped
}

pub fn is_restricted_hostname(host: &str) -> bool {
    let h = normalize_host(host);
    if h.is_empty()
        || h == "localhost"
        || h.ends_with(".localhost")
        || h.ends_with(".local")
        || h.ends_with(".internal")
        || h.ends_with(".home.arpa")
        || h.ends_with(".localdomain")
    {
        return true;
    }
    if let Ok(ip) = h.parse::<IpAddr>() {
        return is_restricted_ip(&ip);
    }
    false
}

pub fn validate_http_url_syntax(raw: &str) -> Result<Url> {
    let parsed = Url::parse(raw.trim()).context("Invalid URL syntax")?;
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        bail!("Unsupported URL scheme '{scheme}': only http and https are allowed");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!("URLs containing embedded credentials are not permitted");
    }
    let Some(host) = parsed.host_str() else {
        bail!("URL has no host");
    };
    if is_restricted_hostname(host) {
        bail!("Access to restricted host '{host}' is blocked");
    }
    Ok(parsed)
}

/// Resolve DNS for `url` and verify every returned IP is public/routable.
/// Returns `(normalized_host, validated_socket_addrs)` for pinned connections (anti-DNS-rebinding).
pub async fn resolve_and_validate_url(raw: &str) -> Result<(Url, String, Vec<SocketAddr>)> {
    let url = validate_http_url_syntax(raw)?;
    let host = normalize_host(url.host_str().context("Missing host")?);
    let port = url.port_or_known_default().context("Missing port")?;

    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_restricted_ip(&ip) {
            bail!("Access to restricted IP {ip} is blocked");
        }
        return Ok((url, host, vec![SocketAddr::new(ip, port)]));
    }

    let lookup_target = format!("{host}:{port}");
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host(&lookup_target)
        .await
        .with_context(|| format!("DNS lookup failed for {host}"))?
        .collect();

    if addrs.is_empty() {
        bail!("DNS resolution returned no addresses for {host}");
    }
    for addr in &addrs {
        let ip = addr.ip();
        if is_restricted_ip(&ip) {
            bail!("Blocked restricted destination IP {ip} resolved for host {host}");
        }
    }

    Ok((url, host, addrs))
}

pub(super) fn build_pinned_client(
    host: &str,
    addrs: &[SocketAddr],
    kind: ClientKind,
) -> Result<Client> {
    let mut builder = Client::builder()
        .user_agent(USER_AGENT)
        .redirect(Policy::none())
        .resolve_to_addrs(host, addrs);

    builder = match kind {
        ClientKind::Metadata => builder.timeout(METADATA_TOTAL_TIMEOUT),
        ClientKind::Media {
            connect_timeout,
            read_timeout,
        } => builder
            .connect_timeout(connect_timeout)
            .read_timeout(read_timeout),
    };

    Ok(builder.build()?)
}

/// Canonical `(scheme, normalized_host, effective_port)` origin tuple for redirect checks.
pub fn url_origin_key(url: &Url) -> (String, String, u16) {
    let scheme = url.scheme().to_ascii_lowercase();
    let host = url.host_str().map(normalize_host).unwrap_or_default();
    let port = url.port_or_known_default().unwrap_or(0);
    (scheme, host, port)
}

/// Strip credential-bearing headers when a redirect crosses origins or downgrades HTTPS -> HTTP.
pub fn strip_sensitive_headers_for_redirect(headers: &mut HeaderMap, from_url: &Url, to_url: &Url) {
    let same_origin = url_origin_key(from_url) == url_origin_key(to_url);
    let scheme_downgrade = from_url.scheme().eq_ignore_ascii_case("https")
        && to_url.scheme().eq_ignore_ascii_case("http");

    if !same_origin || scheme_downgrade {
        headers.remove(AUTHORIZATION);
        headers.remove(PROXY_AUTHORIZATION);
        headers.remove(COOKIE);
        headers.remove("cookie2");
        headers.remove("x-api-key");
        headers.remove("x-auth-token");
    }
    if scheme_downgrade {
        headers.remove(REFERER);
    }
}

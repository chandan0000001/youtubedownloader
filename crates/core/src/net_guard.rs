use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use reqwest::{redirect::Policy, Client, StatusCode};
use serde_json::Value;
use tokio::io::AsyncWriteExt;
use url::Url;

const MAX_REDIRECTS: usize = 5;
const USER_AGENT: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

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

fn build_pinned_client(host: &str, addrs: &[SocketAddr]) -> Result<Client> {
    let client = Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(20))
        .redirect(Policy::none())
        .resolve_to_addrs(host, addrs)
        .build()?;
    Ok(client)
}

/// Perform a GET request following at most `MAX_REDIRECTS` redirects, validating
/// every hop's protocol, credentials, hostname, and resolved IP addresses.
pub async fn fetch_validated_response(raw_url: &str) -> Result<reqwest::Response> {
    let mut current = raw_url.to_string();

    for _hop in 0..=MAX_REDIRECTS {
        let (parsed, host, addrs) = resolve_and_validate_url(&current).await?;
        let client = build_pinned_client(&host, &addrs)?;
        let resp = client.get(parsed.as_str()).send().await?;

        if matches!(
            resp.status(),
            StatusCode::MOVED_PERMANENTLY
                | StatusCode::FOUND
                | StatusCode::SEE_OTHER
                | StatusCode::TEMPORARY_REDIRECT
                | StatusCode::PERMANENT_REDIRECT
        ) {
            let loc = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .context("Redirect missing Location header")?;
            let next_url = parsed
                .join(loc)
                .with_context(|| format!("Invalid redirect URL '{loc}'"))?;
            current = next_url.to_string();
            continue;
        }

        return Ok(resp);
    }

    bail!("Exceeded maximum redirect hops ({MAX_REDIRECTS})")
}

pub async fn fetch_validated_json(raw_url: &str) -> Result<Value> {
    let resp = fetch_validated_response(raw_url).await?;
    if !resp.status().is_success() {
        bail!("HTTP {}", resp.status());
    }
    let json = resp.json::<Value>().await?;
    Ok(json)
}

pub async fn fetch_validated_text(raw_url: &str) -> Result<String> {
    let resp = fetch_validated_response(raw_url).await?;
    if !resp.status().is_success() {
        bail!("HTTP {}", resp.status());
    }
    let text = resp.text().await?;
    Ok(text)
}

pub async fn stream_validated_to_file(raw_url: &str, dest: &Path) -> Result<()> {
    let mut resp = fetch_validated_response(raw_url).await?;
    if !resp.status().is_success() {
        bail!("HTTP {}", resp.status());
    }
    let mut file = tokio::fs::File::create(dest).await?;
    while let Some(chunk) = resp.chunk().await? {
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_restricted_ips_v4_and_v6() {
        assert!(is_restricted_ip(&"127.0.0.1".parse().unwrap()));
        assert!(is_restricted_ip(&"10.0.0.5".parse().unwrap()));
        assert!(is_restricted_ip(&"172.16.12.1".parse().unwrap()));
        assert!(is_restricted_ip(&"192.168.1.42".parse().unwrap()));
        assert!(is_restricted_ip(&"169.254.169.254".parse().unwrap()));
        assert!(is_restricted_ip(&"100.64.0.1".parse().unwrap()));
        assert!(is_restricted_ip(&"224.0.0.1".parse().unwrap()));
        assert!(is_restricted_ip(&"0.0.0.0".parse().unwrap()));

        assert!(is_restricted_ip(&"::1".parse().unwrap()));
        assert!(is_restricted_ip(&"::".parse().unwrap()));
        assert!(is_restricted_ip(&"fe80::1".parse().unwrap()));
        assert!(is_restricted_ip(&"fc00::1".parse().unwrap()));
        assert!(is_restricted_ip(&"ff02::1".parse().unwrap()));
        assert!(is_restricted_ip(&"::ffff:127.0.0.1".parse().unwrap()));
        assert!(is_restricted_ip(&"::ffff:169.254.169.254".parse().unwrap()));

        assert!(!is_restricted_ip(&"8.8.8.8".parse().unwrap()));
        assert!(!is_restricted_ip(&"142.250.190.78".parse().unwrap()));
        assert!(!is_restricted_ip(&"2606:4700:4700::1111".parse().unwrap()));
    }

    #[test]
    fn test_url_syntax_validation() {
        assert!(validate_http_url_syntax("https://www.youtube.com/watch?v=dQw4w9WgXcQ").is_ok());
        assert!(validate_http_url_syntax("file:///etc/passwd").is_err());
        assert!(validate_http_url_syntax("javascript:alert(1)").is_err());
        assert!(validate_http_url_syntax("ftp://example.com/a.mp4").is_err());
        assert!(validate_http_url_syntax("https://user:pass@www.youtube.com/").is_err());
        assert!(validate_http_url_syntax("https://youtube.com@evil.com/").is_err());
        assert!(validate_http_url_syntax("http://127.0.0.1:5050/api/settings").is_err());
        assert!(validate_http_url_syntax("http://169.254.169.254/latest/meta-data").is_err());
        assert!(validate_http_url_syntax("http://localhost:8080").is_err());
        assert!(validate_http_url_syntax("http://[::1]:5050").is_err());
        assert!(validate_http_url_syntax("http://[::ffff:127.0.0.1]/").is_err());
    }
}

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use reqwest::header::{HeaderMap, AUTHORIZATION, COOKIE, PROXY_AUTHORIZATION, REFERER};
use reqwest::{redirect::Policy, Client, StatusCode};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use url::Url;

const MAX_REDIRECTS: usize = 5;
const METADATA_TOTAL_TIMEOUT: Duration = Duration::from_secs(20);
const MEDIA_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const MEDIA_READ_TIMEOUT: Duration = Duration::from_secs(30);
const USER_AGENT: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub fn default_max_metadata_bytes() -> usize {
    std::env::var("PROTUBE_MAX_METADATA_BYTES")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(8 * 1024 * 1024) // 8 MiB
        .clamp(16 * 1024, 64 * 1024 * 1024)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClientKind {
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

fn build_pinned_client(host: &str, addrs: &[SocketAddr], kind: ClientKind) -> Result<Client> {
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

/// Consume an HTTP response body into memory while strictly bounding decompressed byte count.
pub async fn read_bounded_response_bytes(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    if let Some(cl) = resp.content_length() {
        if cl > max_bytes as u64 {
            bail!(
                "Response Content-Length ({cl} bytes) exceeds maximum allowed limit ({max_bytes} bytes)"
            );
        }
    }

    let initial_cap = resp
        .content_length()
        .map(|cl| (cl as usize).min(max_bytes).min(256 * 1024))
        .unwrap_or(8 * 1024);
    let mut out = Vec::with_capacity(initial_cap);

    while let Some(chunk) = resp.chunk().await? {
        if out.len().saturating_add(chunk.len()) > max_bytes {
            bail!("Response body exceeded maximum allowed size ({max_bytes} bytes)");
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

async fn fetch_validated_with_kind(
    raw_url: &str,
    kind: ClientKind,
    allow_loopback_for_test: bool,
) -> Result<reqwest::Response> {
    fetch_validated_with_headers(raw_url, &HeaderMap::new(), kind, allow_loopback_for_test).await
}

async fn fetch_validated_with_headers(
    raw_url: &str,
    initial_headers: &HeaderMap,
    kind: ClientKind,
    allow_loopback_for_test: bool,
) -> Result<reqwest::Response> {
    let mut current = raw_url.to_string();
    let mut active_headers = initial_headers.clone();

    for _hop in 0..=MAX_REDIRECTS {
        let (parsed, host, addrs) = if allow_loopback_for_test {
            let parsed = validate_http_url_syntax_allow_loopback(&current)?;
            let host = normalize_host(parsed.host_str().context("Missing host")?);
            let port = parsed.port_or_known_default().context("Missing port")?;
            let resolved: Vec<SocketAddr> = tokio::net::lookup_host(format!("{host}:{port}"))
                .await?
                .collect();
            (parsed, host, resolved)
        } else {
            resolve_and_validate_url(&current).await?
        };
        let client = build_pinned_client(&host, &addrs, kind)?;
        let resp = client
            .get(parsed.as_str())
            .headers(active_headers.clone())
            .send()
            .await?;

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
            strip_sensitive_headers_for_redirect(&mut active_headers, &parsed, &next_url);
            current = next_url.to_string();
            continue;
        }

        return Ok(resp);
    }

    bail!("Exceeded maximum redirect hops ({MAX_REDIRECTS})")
}

fn validate_http_url_syntax_allow_loopback(raw: &str) -> Result<Url> {
    let parsed = Url::parse(raw.trim()).context("Invalid URL syntax")?;
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        bail!("Unsupported URL scheme '{scheme}': only http and https are allowed");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!("URLs containing embedded credentials are not permitted");
    }
    Ok(parsed)
}

/// Perform a GET request following at most `MAX_REDIRECTS` redirects, validating
/// every hop's protocol, credentials, hostname, and resolved IP addresses (HTML/JSON timeout).
pub async fn fetch_validated_response(raw_url: &str) -> Result<reqwest::Response> {
    fetch_validated_with_kind(raw_url, ClientKind::Metadata, false).await
}

/// Perform a GET request for media streaming (no total cutoff timeout; uses connect + read timeout).
pub async fn fetch_validated_media_response(raw_url: &str) -> Result<reqwest::Response> {
    fetch_validated_with_kind(
        raw_url,
        ClientKind::Media {
            connect_timeout: MEDIA_CONNECT_TIMEOUT,
            read_timeout: MEDIA_READ_TIMEOUT,
        },
        false,
    )
    .await
}

async fn fetch_validated_instagram_hops(
    raw_url: &str,
    mut headers: HeaderMap,
    stop_on_post_redirect: bool,
    allow_loopback_for_test: bool,
) -> Result<(Url, reqwest::Response)> {
    use crate::detector::is_instagram_host;

    let mut current = raw_url.to_string();

    for _hop in 0..=MAX_REDIRECTS {
        let (parsed, host, addrs) = if allow_loopback_for_test {
            let parsed = validate_http_url_syntax_allow_loopback(&current)?;
            let host = normalize_host(parsed.host_str().context("Missing host")?);
            let port = parsed.port_or_known_default().context("Missing port")?;
            let resolved: Vec<SocketAddr> = tokio::net::lookup_host(format!("{host}:{port}"))
                .await?
                .collect();
            (parsed, host, resolved)
        } else {
            let (parsed, host, addrs) = resolve_and_validate_url(&current).await?;
            if !parsed.scheme().eq_ignore_ascii_case("https") {
                bail!("Instagram request refused non-HTTPS URL");
            }
            if !is_instagram_host(&host) {
                bail!("Refused redirect off Instagram domain to unsupported host '{host}'");
            }
            (parsed, host, addrs)
        };

        let client = build_pinned_client(&host, &addrs, ClientKind::Metadata)?;
        let resp = client
            .get(parsed.as_str())
            .headers(headers.clone())
            .send()
            .await?;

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
                .context("Instagram redirect missing Location header")?;
            let next_url = parsed
                .join(loc)
                .with_context(|| format!("Invalid redirect URL '{loc}'"))?;
            if !allow_loopback_for_test {
                let next_host = normalize_host(next_url.host_str().unwrap_or(""));
                if !next_url.scheme().eq_ignore_ascii_case("https") {
                    bail!("Instagram redirect attempted HTTPS downgrade");
                }
                if !is_instagram_host(&next_host) {
                    bail!("Refused Instagram redirect to untrusted external host '{next_host}'");
                }
            }
            strip_sensitive_headers_for_redirect(&mut headers, &parsed, &next_url);
            current = next_url.to_string();
            if stop_on_post_redirect
                && (crate::detector::extract_instagram_post_parts(&current).is_some()
                    || crate::detector::classify_deferred_instagram_url(&next_url).is_some())
            {
                let _ =
                    resolve_and_validate_url_or_loopback(&current, allow_loopback_for_test).await?;
                return Ok((next_url, resp));
            }
            continue;
        }

        return Ok((parsed, resp));
    }

    bail!("Exceeded maximum Instagram redirect hops ({MAX_REDIRECTS})")
}

/// Perform a GET request for Instagram `/share/` URLs with Sec-Fetch navigation headers,
/// validating every redirect hop against `is_instagram_host` and returning the resolved URL + response.
pub async fn fetch_validated_instagram_navigation(
    raw_url: &str,
    allow_loopback_for_test: bool,
) -> Result<(Url, reqwest::Response)> {
    use reqwest::header::HeaderValue;

    let mut headers = HeaderMap::new();
    headers.insert("Sec-Fetch-Dest", HeaderValue::from_static("empty"));
    headers.insert("Sec-Fetch-Mode", HeaderValue::from_static("navigate"));
    headers.insert("Sec-Fetch-Site", HeaderValue::from_static("same-origin"));

    fetch_validated_instagram_hops(raw_url, headers, true, allow_loopback_for_test).await
}

/// Perform an anonymous GET document fetch for an Instagram post/reel page with browser
/// document navigation headers, enforcing HTTPS + Instagram host pinning + bounded UTF-8 HTML read.
pub async fn fetch_validated_instagram_document_text(
    raw_url: &str,
    allow_loopback_for_test: bool,
) -> Result<(Url, String)> {
    use reqwest::header::{HeaderValue, ACCEPT, ACCEPT_LANGUAGE};

    let mut headers = HeaderMap::new();
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
    );
    headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("en-US,en;q=0.9"));
    headers.insert("Sec-Fetch-Dest", HeaderValue::from_static("document"));
    headers.insert("Sec-Fetch-Mode", HeaderValue::from_static("navigate"));
    headers.insert("Sec-Fetch-Site", HeaderValue::from_static("none"));

    let (final_url, resp) =
        fetch_validated_instagram_hops(raw_url, headers, false, allow_loopback_for_test).await?;

    let path = final_url.path();
    if path.contains("/accounts/login") {
        bail!("Authentication required: Instagram redirected to login page");
    }
    if path.contains("/challenge") {
        bail!("Session expired or challenged: Instagram redirected to challenge");
    }

    let status = resp.status();
    if status.as_u16() == 404 {
        bail!("HTTP 404 Not Found: Instagram post unavailable or deleted");
    }
    if status.as_u16() == 429 {
        bail!("HTTP 429 Too Many Requests: Instagram rate limited");
    }
    if !status.is_success() {
        bail!(
            "HTTP {}: Instagram post document fetch rejected",
            status.as_u16()
        );
    }

    let bytes = read_bounded_response_bytes(resp, default_max_metadata_bytes()).await?;
    let text =
        String::from_utf8(bytes).context("Instagram document response is not valid UTF-8")?;
    Ok((final_url, text))
}

async fn resolve_and_validate_url_or_loopback(
    current: &str,
    allow_loopback_for_test: bool,
) -> Result<(Url, String, Vec<SocketAddr>)> {
    if allow_loopback_for_test {
        let parsed = validate_http_url_syntax_allow_loopback(current)?;
        let host = normalize_host(parsed.host_str().context("Missing host")?);
        let port = parsed.port_or_known_default().context("Missing port")?;
        let resolved: Vec<SocketAddr> = tokio::net::lookup_host(format!("{host}:{port}"))
            .await?
            .collect();
        Ok((parsed, host, resolved))
    } else {
        resolve_and_validate_url(current).await
    }
}

pub async fn fetch_validated_json(raw_url: &str) -> Result<Value> {
    let resp = fetch_validated_response(raw_url).await?;
    if !resp.status().is_success() {
        bail!("HTTP {}", resp.status());
    }
    let bytes = read_bounded_response_bytes(resp, default_max_metadata_bytes()).await?;
    let json: Value =
        serde_json::from_slice(&bytes).context("Failed to parse bounded JSON response")?;
    Ok(json)
}

pub async fn fetch_validated_text(raw_url: &str) -> Result<String> {
    let resp = fetch_validated_response(raw_url).await?;
    if !resp.status().is_success() {
        bail!("HTTP {}", resp.status());
    }
    let bytes = read_bounded_response_bytes(resp, default_max_metadata_bytes()).await?;
    let text = String::from_utf8(bytes).context("Metadata response is not valid UTF-8")?;
    Ok(text)
}

pub async fn stream_validated_to_file(raw_url: &str, dest: &Path) -> Result<()> {
    let (_tx1, cancel_rx) = watch::channel(false);
    let (_tx2, shutdown_rx) = watch::channel(false);
    stream_media_with_options(
        raw_url,
        dest,
        cancel_rx,
        shutdown_rx,
        MEDIA_READ_TIMEOUT,
        false,
    )
    .await
}

pub async fn stream_validated_media_to_file(
    raw_url: &str,
    dest: &Path,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
) -> Result<()> {
    stream_media_with_options(
        raw_url,
        dest,
        cancel_rx,
        shutdown_rx,
        MEDIA_READ_TIMEOUT,
        false,
    )
    .await
}

async fn stream_media_with_options(
    raw_url: &str,
    dest: &Path,
    mut cancel_rx: watch::Receiver<bool>,
    mut shutdown_rx: watch::Receiver<bool>,
    read_timeout: Duration,
    allow_loopback_for_test: bool,
) -> Result<()> {
    let mut resp = fetch_validated_with_kind(
        raw_url,
        ClientKind::Media {
            connect_timeout: MEDIA_CONNECT_TIMEOUT,
            read_timeout,
        },
        allow_loopback_for_test,
    )
    .await?;
    if !resp.status().is_success() {
        bail!("HTTP {}", resp.status());
    }
    let mut file = tokio::fs::File::create(dest).await?;
    loop {
        if *cancel_rx.borrow() || *shutdown_rx.borrow() {
            bail!("Cancelled by user");
        }
        tokio::select! {
            _ = cancel_rx.changed() => {
                if *cancel_rx.borrow() {
                    bail!("Cancelled by user");
                }
            }
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    bail!("Cancelled by shutdown");
                }
            }
            chunk = tokio::time::timeout(read_timeout, resp.chunk()) => {
                match chunk {
                    Ok(Ok(Some(bytes))) => {
                        file.write_all(&bytes).await?;
                    }
                    Ok(Ok(None)) => break,
                    Ok(Err(e)) => return Err(e.into()),
                    Err(_) => bail!("Media transfer stalled (no data received within read timeout)"),
                }
            }
        }
    }
    file.flush().await?;
    Ok(())
}

/// Localhost-bound SSRF-validating HTTP/CONNECT forward proxy for external subprocesses (e.g., `yt-dlp`).
/// Every tunnel (`CONNECT host:port`) or plain HTTP proxy request is DNS-resolved through
/// `resolve_and_validate_url` before opening the upstream TCP socket, blocking loopback,
/// private, link-local, metadata, and multicast destinations even across subprocess redirects.
pub struct SsrfConnectProxy {
    port: u16,
    unix_socket_path: Option<PathBuf>,
    shutdown_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
    unix_task: Option<JoinHandle<()>>,
}

#[cfg(unix)]
fn allocate_short_bridge_socket_path() -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    let id = &uuid::Uuid::new_v4().simple().to_string()[..12];
    let fname = format!("pt_b_{id}.sock");
    if let Ok(rt_dir) = std::env::var("XDG_RUNTIME_DIR") {
        let p = PathBuf::from(&rt_dir);
        if p.is_dir() && p.join(&fname).as_os_str().as_bytes().len() < 100 {
            return p.join(fname);
        }
    }
    std::env::temp_dir().join(fname)
}

impl SsrfConnectProxy {
    pub async fn start() -> Result<Self> {
        Self::start_inner(false).await
    }

    pub async fn start_with_unix_bridge() -> Result<Self> {
        Self::start_inner(cfg!(unix)).await
    }

    async fn start_inner(with_unix: bool) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    accepted = listener.accept() => {
                        let Ok((stream, _peer)) = accepted else {
                            break;
                        };
                        tokio::spawn(async move {
                            let _ = handle_proxy_client(stream).await;
                        });
                    }
                }
            }
        });

        let mut unix_socket_path = None;
        let mut unix_task = None;

        #[cfg(unix)]
        if with_unix {
            use std::os::unix::fs::PermissionsExt;
            let sock_path = allocate_short_bridge_socket_path();
            let _ = std::fs::remove_file(&sock_path);
            let unix_listener = tokio::net::UnixListener::bind(&sock_path)
                .with_context(|| format!("bind AF_UNIX SSRF bridge at {:?}", sock_path))?;
            let _ = std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));
            let mut rx = shutdown_tx.subscribe();
            let ut = tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = rx.changed() => {
                            if *rx.borrow() {
                                break;
                            }
                        }
                        accepted = unix_listener.accept() => {
                            let Ok((stream, _addr)) = accepted else {
                                break;
                            };
                            tokio::spawn(async move {
                                if let Err(e) = handle_proxy_client(stream).await {
                                    tracing::debug!("unix proxy client err: {e}");
                                }
                            });
                        }
                    }
                }
            });
            unix_socket_path = Some(sock_path);
            unix_task = Some(ut);
        }

        #[cfg(not(unix))]
        let _ = with_unix;

        Ok(Self {
            port,
            unix_socket_path,
            shutdown_tx,
            task,
            unix_task,
        })
    }

    pub fn proxy_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn unix_socket_path(&self) -> Option<&Path> {
        self.unix_socket_path.as_deref()
    }
}

impl Drop for SsrfConnectProxy {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        self.task.abort();
        if let Some(ref ut) = self.unix_task {
            ut.abort();
        }
        if let Some(ref p) = self.unix_socket_path {
            std::fs::remove_file(p).ok();
        }
    }
}

async fn write_proxy_error<S: AsyncWrite + Unpin>(client: &mut S, code: u16, msg: &str) {
    let resp = format!(
        "HTTP/1.1 {code} Forbidden\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{msg}",
        msg.len()
    );
    let _ = client.write_all(resp.as_bytes()).await;
}

async fn resolve_proxy_target_host_port(host: &str, port: u16) -> Result<Vec<SocketAddr>> {
    let synthetic = if host.contains(':') && !host.starts_with('[') {
        format!("https://[{host}]:{port}/")
    } else {
        format!("https://{host}:{port}/")
    };
    let (_, _, addrs) = resolve_and_validate_url(&synthetic).await?;
    Ok(addrs)
}

async fn handle_proxy_client<S: AsyncRead + AsyncWrite + Unpin + Send>(client: S) -> Result<()> {
    let mut reader = BufReader::new(client);
    let mut request_line = String::new();
    let n = tokio::time::timeout(Duration::from_secs(10), reader.read_line(&mut request_line))
        .await
        .context("Proxy request line timeout")??;
    if n == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 3 {
        let mut s = reader.into_inner();
        write_proxy_error(&mut s, 400, "Malformed proxy request").await;
        return Ok(());
    }
    let method = parts[0];
    let target = parts[1];
    let version = parts[2];

    let mut headers = Vec::new();
    let mut total_hdr_bytes = 0usize;
    let header_read = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let mut line = String::new();
            let read_n = reader.read_line(&mut line).await?;
            total_hdr_bytes += read_n;
            if read_n == 0 || line == "\r\n" || line == "\n" || total_hdr_bytes > 32 * 1024 {
                break;
            }
            let lower = line.to_ascii_lowercase();
            if !lower.starts_with("proxy-connection:") && !lower.starts_with("proxy-authorization:")
            {
                headers.push(line);
            }
        }
        Ok::<(), anyhow::Error>(())
    })
    .await;
    match header_read {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(e),
        Err(_) => bail!("Proxy request header timeout"),
    }

    if method.eq_ignore_ascii_case("CONNECT") {
        let Ok(parsed) = Url::parse(&format!("https://{target}/")) else {
            let mut s = reader.into_inner();
            write_proxy_error(&mut s, 400, "Invalid CONNECT authority").await;
            return Ok(());
        };
        let host = parsed.host_str().unwrap_or("");
        let port = parsed.port().unwrap_or(443);
        let addrs = match resolve_proxy_target_host_port(host, port).await {
            Ok(a) => a,
            Err(err) => {
                let mut s = reader.into_inner();
                write_proxy_error(&mut s, 403, &format!("Blocked by SSRF proxy: {err}")).await;
                return Ok(());
            }
        };

        let mut upstream = None;
        for addr in addrs {
            if let Ok(Ok(sock)) =
                tokio::time::timeout(MEDIA_CONNECT_TIMEOUT, TcpStream::connect(addr)).await
            {
                upstream = Some(sock);
                break;
            }
        }
        let Some(mut upstream_sock) = upstream else {
            let mut s = reader.into_inner();
            write_proxy_error(&mut s, 502, "Upstream connection failed").await;
            return Ok(());
        };

        let mut client_sock = reader.into_inner();
        client_sock
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await?;
        let _ = tokio::io::copy_bidirectional(&mut client_sock, &mut upstream_sock).await;
        return Ok(());
    }

    // Plain HTTP proxy request: `GET http://example.com/path HTTP/1.1`
    let (parsed, _, addrs) = match resolve_and_validate_url(target).await {
        Ok(ok) => ok,
        Err(err) => {
            let mut s = reader.into_inner();
            write_proxy_error(&mut s, 403, &format!("Blocked by SSRF proxy: {err}")).await;
            return Ok(());
        }
    };
    if parsed.scheme() != "http" {
        let mut s = reader.into_inner();
        write_proxy_error(&mut s, 403, "Only http:// supported without CONNECT").await;
        return Ok(());
    }

    let mut upstream = None;
    for addr in addrs {
        if let Ok(Ok(sock)) =
            tokio::time::timeout(MEDIA_CONNECT_TIMEOUT, TcpStream::connect(addr)).await
        {
            upstream = Some(sock);
            break;
        }
    }
    let Some(mut upstream_sock) = upstream else {
        let mut s = reader.into_inner();
        write_proxy_error(&mut s, 502, "Upstream HTTP connection failed").await;
        return Ok(());
    };

    let path_and_query = match parsed.query() {
        Some(q) => format!("{}?{q}", parsed.path()),
        None => parsed.path().to_string(),
    };
    upstream_sock
        .write_all(format!("{method} {path_and_query} {version}\r\n").as_bytes())
        .await?;
    for h in headers {
        upstream_sock.write_all(h.as_bytes()).await?;
    }
    upstream_sock.write_all(b"\r\n").await?;

    let pre_buffered = reader.buffer().to_vec();
    let mut client_sock = reader.into_inner();
    if !pre_buffered.is_empty() {
        upstream_sock.write_all(&pre_buffered).await?;
    }
    let _ = tokio::io::copy_bidirectional(&mut client_sock, &mut upstream_sock).await;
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

    #[tokio::test]
    async fn test_media_transfer_outlasts_per_chunk_timeout_and_fails_on_stall() {
        use tokio::io::AsyncReadExt;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        tokio::spawn(async move {
            for _ in 0..3 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut req = [0u8; 1024];
                    let n = sock.read(&mut req).await.unwrap_or(0);
                    let text = String::from_utf8_lossy(&req[..n]);
                    if text.contains("/slow") {
                        // Send 10 chunks every 80ms = 800ms total (> 250ms read timeout!), verifying
                        // no total request timeout cuts off healthy streaming transfers.
                        let _ = sock
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\nConnection: close\r\n\r\n")
                            .await;
                        for _ in 0..10 {
                            let _ = sock.write_all(b"12345").await;
                            tokio::time::sleep(Duration::from_millis(80)).await;
                        }
                    } else if text.contains("/stall") {
                        let _ = sock
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n")
                            .await;
                        let _ = sock.write_all(b"abc").await;
                        tokio::time::sleep(Duration::from_secs(2)).await;
                    }
                });
            }
        });

        let tmp = std::env::temp_dir().join(format!("protube_ng_t_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let (_c_tx, c_rx) = watch::channel(false);
        let (_s_tx, s_rx) = watch::channel(false);

        // Slow healthy stream lasts 800ms (> 250ms read_timeout) and must succeed
        let slow_dest = tmp.join("slow.bin");
        stream_media_with_options(
            &format!("http://127.0.0.1:{port}/slow"),
            &slow_dest,
            c_rx.clone(),
            s_rx.clone(),
            Duration::from_millis(250),
            true,
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(&slow_dest).unwrap().len(), 50);

        // Stalled stream must fail cleanly after read timeout
        let stall_dest = tmp.join("stall.bin");
        let stall_res = stream_media_with_options(
            &format!("http://127.0.0.1:{port}/stall"),
            &stall_dest,
            c_rx.clone(),
            s_rx.clone(),
            Duration::from_millis(200),
            true,
        )
        .await;
        assert!(stall_res.is_err());

        // Cancel stops active download inside chunk loop
        let (c_tx2, c_rx2) = watch::channel(false);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            let _ = c_tx2.send(true);
        });
        let cancel_res = stream_media_with_options(
            &format!("http://127.0.0.1:{port}/stall"),
            &tmp.join("cancel.bin"),
            c_rx2,
            s_rx,
            Duration::from_secs(5),
            true,
        )
        .await;
        assert!(cancel_res
            .unwrap_err()
            .to_string()
            .to_lowercase()
            .contains("cancelled"));

        std::fs::remove_dir_all(&tmp).ok();
    }

    #[tokio::test]
    async fn test_cross_origin_and_downgrade_redirect_strips_sensitive_headers() {
        use tokio::io::AsyncReadExt;
        use tokio::net::TcpListener;

        let target_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_port = target_listener.local_addr().unwrap().port();
        let captured_headers = std::sync::Arc::new(tokio::sync::Mutex::new(String::new()));
        let captured_clone = captured_headers.clone();

        tokio::spawn(async move {
            if let Ok((mut sock, _)) = target_listener.accept().await {
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                *captured_clone.lock().await = String::from_utf8_lossy(&buf[..n]).to_string();
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            }
        });

        let redirector = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let redir_port = redirector.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = redirector.accept().await {
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let msg = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{target_port}/cdn\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = sock.write_all(msg.as_bytes()).await;
            }
        });

        let mut hdrs = HeaderMap::new();
        hdrs.insert(AUTHORIZATION, "Bearer super-secret-token".parse().unwrap());
        hdrs.insert(COOKIE, "session=secret-cookie".parse().unwrap());
        hdrs.insert("x-custom-safe", "public-val".parse().unwrap());

        let resp = fetch_validated_with_headers(
            &format!("http://127.0.0.1:{redir_port}/start"),
            &hdrs,
            ClientKind::Metadata,
            true,
        )
        .await
        .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let seen = captured_headers.lock().await.to_ascii_lowercase();
        assert!(
            !seen.contains("authorization:") && !seen.contains("super-secret-token"),
            "Authorization header must be stripped on cross-origin redirect, saw: {seen}"
        );
        assert!(
            !seen.contains("cookie:") && !seen.contains("secret-cookie"),
            "Cookie header must be stripped on cross-origin redirect, saw: {seen}"
        );
        assert!(
            seen.contains("x-custom-safe: public-val"),
            "Non-credential custom headers should be preserved"
        );

        // HTTPS -> HTTP downgrade strips Referer as well
        let mut downgrade_hdrs = HeaderMap::new();
        downgrade_hdrs.insert(AUTHORIZATION, "Bearer tok".parse().unwrap());
        downgrade_hdrs.insert(REFERER, "https://example.com/private".parse().unwrap());
        strip_sensitive_headers_for_redirect(
            &mut downgrade_hdrs,
            &Url::parse("https://example.com/a").unwrap(),
            &Url::parse("http://example.com/b").unwrap(),
        );
        assert!(!downgrade_hdrs.contains_key(AUTHORIZATION));
        assert!(!downgrade_hdrs.contains_key(REFERER));
    }

    #[tokio::test]
    async fn test_bounded_metadata_response_rejects_oversized_payloads() {
        use tokio::io::AsyncReadExt;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.contains("/declared-big") {
                        let _ = sock
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 50000000\r\nConnection: close\r\n\r\nhi")
                            .await;
                    } else {
                        // Missing Content-Length (chunked / streamed close) sending 2000 bytes
                        let _ = sock
                            .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")
                            .await;
                        let big = vec![b'a'; 2000];
                        let _ = sock.write_all(&big).await;
                    }
                });
            }
        });

        let resp1 = fetch_validated_with_kind(
            &format!("http://127.0.0.1:{port}/declared-big"),
            ClientKind::Metadata,
            true,
        )
        .await
        .unwrap();
        let err1 = read_bounded_response_bytes(resp1, 1024).await.unwrap_err();
        assert!(err1.to_string().contains("exceeds maximum allowed"));

        let resp2 = fetch_validated_with_kind(
            &format!("http://127.0.0.1:{port}/streamed-big"),
            ClientKind::Metadata,
            true,
        )
        .await
        .unwrap();
        let err2 = read_bounded_response_bytes(resp2, 1024).await.unwrap_err();
        assert!(err2.to_string().contains("exceeded maximum allowed"));
    }

    #[tokio::test]
    async fn test_ssrf_connect_proxy_blocks_loopback_and_metadata_targets() {
        use tokio::io::AsyncReadExt;

        let proxy = SsrfConnectProxy::start().await.unwrap();
        let proxy_addr = format!("127.0.0.1:{}", proxy.port);

        for target in ["127.0.0.1:80", "169.254.169.254:80", "localhost:5050"] {
            let mut stream = TcpStream::connect(&proxy_addr).await.unwrap();
            let req = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n");
            stream.write_all(req.as_bytes()).await.unwrap();
            let mut resp = [0u8; 512];
            let n = stream.read(&mut resp).await.unwrap();
            let txt = String::from_utf8_lossy(&resp[..n]);
            assert!(
                txt.starts_with("HTTP/1.1 403"),
                "proxy must reject {target} with 403, got: {txt}"
            );
        }
    }
}

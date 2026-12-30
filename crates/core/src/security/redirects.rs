use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use reqwest::header::HeaderMap;
use reqwest::StatusCode;
use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;
use url::Url;

use super::url_policy::{
    build_pinned_client, default_max_metadata_bytes, normalize_host, resolve_and_validate_url,
    strip_sensitive_headers_for_redirect, ClientKind, MAX_REDIRECTS, MEDIA_CONNECT_TIMEOUT,
    MEDIA_READ_TIMEOUT,
};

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

#[doc(hidden)]
pub async fn fetch_validated_with_kind(
    raw_url: &str,
    kind: ClientKind,
    allow_loopback_for_test: bool,
) -> Result<reqwest::Response> {
    fetch_validated_with_headers(raw_url, &HeaderMap::new(), kind, allow_loopback_for_test).await
}

#[doc(hidden)]
pub async fn fetch_validated_with_headers(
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

#[doc(hidden)]
pub fn validate_http_url_syntax_allow_loopback(raw: &str) -> Result<Url> {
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

async fn fetch_validated_domain_hops<F, S>(
    domain_label: &str,
    raw_url: &str,
    mut headers: HeaderMap,
    allow_host: F,
    stop_on_redirect: S,
    allow_loopback_for_test: bool,
) -> Result<(Url, reqwest::Response)>
where
    F: Fn(&str) -> bool,
    S: Fn(&Url) -> bool,
{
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
                bail!("{domain_label} request refused non-HTTPS URL");
            }
            if !allow_host(&host) {
                bail!("Refused redirect off {domain_label} domain to unsupported host '{host}'");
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
                .with_context(|| format!("{domain_label} redirect missing Location header"))?;
            let next_url = parsed
                .join(loc)
                .with_context(|| format!("Invalid redirect URL '{loc}'"))?;
            if !allow_loopback_for_test {
                let next_host = normalize_host(next_url.host_str().unwrap_or(""));
                if !next_url.scheme().eq_ignore_ascii_case("https") {
                    bail!("{domain_label} redirect attempted HTTPS downgrade");
                }
                if !allow_host(&next_host) {
                    bail!(
                        "Refused {domain_label} redirect to untrusted external host '{next_host}'"
                    );
                }
            }
            strip_sensitive_headers_for_redirect(&mut headers, &parsed, &next_url);
            current = next_url.to_string();
            if stop_on_redirect(&next_url) {
                let _ =
                    resolve_and_validate_url_or_loopback(&current, allow_loopback_for_test).await?;
                return Ok((next_url, resp));
            }
            continue;
        }

        return Ok((parsed, resp));
    }

    bail!("Exceeded maximum {domain_label} redirect hops ({MAX_REDIRECTS})")
}

async fn fetch_validated_instagram_hops(
    raw_url: &str,
    headers: HeaderMap,
    stop_on_post_redirect: bool,
    allow_loopback_for_test: bool,
) -> Result<(Url, reqwest::Response)> {
    fetch_validated_domain_hops(
        "Instagram",
        raw_url,
        headers,
        crate::detector::is_instagram_host,
        |next_url| {
            stop_on_post_redirect
                && (crate::detector::extract_instagram_post_parts(next_url.as_str()).is_some()
                    || crate::detector::classify_deferred_instagram_url(next_url).is_some())
        },
        allow_loopback_for_test,
    )
    .await
}

/// Resolve a Reddit `/s/` or `redd.it` redirect safely without following off-domain redirects,
/// returning the canonical Reddit URL.
pub async fn resolve_reddit_share_url(raw_url: &str, allow_loopback_for_test: bool) -> Result<Url> {
    use reqwest::header::{HeaderValue, USER_AGENT};
    let mut headers = HeaderMap::new();
    headers.insert(
        USER_AGENT,
        HeaderValue::from_static("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"),
    );
    headers.insert("Sec-Fetch-Dest", HeaderValue::from_static("document"));
    headers.insert("Sec-Fetch-Mode", HeaderValue::from_static("navigate"));
    headers.insert("Sec-Fetch-Site", HeaderValue::from_static("none"));

    let (resolved, _) = fetch_validated_domain_hops(
        "Reddit",
        raw_url,
        headers,
        crate::detector::is_reddit_host,
        |next_url| {
            let path = next_url.path().to_ascii_lowercase();
            path.contains("/comments/") || path.contains("/gallery/")
        },
        allow_loopback_for_test,
    )
    .await?;
    Ok(resolved)
}

/// Fetch a Reddit/redditmedia embed document with browser navigation headers, host pinning,
/// and bounded UTF-8 text capture.
pub async fn fetch_validated_reddit_document_text(
    raw_url: &str,
    allow_loopback_for_test: bool,
) -> Result<(Url, String)> {
    use reqwest::header::{HeaderValue, ACCEPT, ACCEPT_LANGUAGE, USER_AGENT};

    let mut headers = HeaderMap::new();
    headers.insert(
        USER_AGENT,
        HeaderValue::from_static("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"),
    );
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
    );
    headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("en-US,en;q=0.9"));
    headers.insert("Sec-Fetch-Dest", HeaderValue::from_static("document"));
    headers.insert("Sec-Fetch-Mode", HeaderValue::from_static("navigate"));
    headers.insert("Sec-Fetch-Site", HeaderValue::from_static("none"));

    let (final_url, resp) = fetch_validated_domain_hops(
        "Reddit",
        raw_url,
        headers,
        crate::detector::is_reddit_host,
        |_| false,
        allow_loopback_for_test,
    )
    .await?;

    if !resp.status().is_success() {
        bail!("Reddit returned HTTP {}", resp.status());
    }
    let bytes = read_bounded_response_bytes(resp, default_max_metadata_bytes()).await?;
    let body = String::from_utf8(bytes).context("Reddit embed HTML is not valid UTF-8")?;
    Ok((final_url, body))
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
    use reqwest::header::{HeaderValue, ACCEPT, ACCEPT_LANGUAGE, USER_AGENT};

    let mut headers = HeaderMap::new();
    headers.insert(
        USER_AGENT,
        HeaderValue::from_static("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"),
    );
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

#[doc(hidden)]
pub async fn stream_media_with_options(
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

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use url::Url;

use super::url_policy::{resolve_and_validate_url, MEDIA_CONNECT_TIMEOUT};

/// Localhost-bound SSRF-validating HTTP/CONNECT forward proxy for external subprocesses (e.g., `yt-dlp`).
/// Every tunnel (`CONNECT host:port`) or plain HTTP proxy request is DNS-resolved through
/// `resolve_and_validate_url` before opening the upstream TCP socket, blocking loopback,
/// private, link-local, metadata, and multicast destinations even across subprocess redirects.
pub struct SsrfConnectProxy {
    #[doc(hidden)]
    pub port: u16,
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

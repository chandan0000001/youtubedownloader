use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr};

use anyhow::{bail, Context, Result};
use dialoguer::{theme::ColorfulTheme, Confirm};
use tokio::net::TcpListener;

pub const DEFAULT_WEB_PORT: u16 = 5050;
const MAX_AUTO_ALLOC_ATTEMPTS: usize = 32;
const MAX_ALTERNATIVE_SCAN: u16 = 20;

/// Complete WHATWG Fetch Standard restricted port list (ports blocked by major browsers
/// such as Chrome, Firefox, Edge, and Safari for HTTP/HTTPS navigation).
const BROWSER_RESTRICTED_PORTS: &[(u16, &str)] = &[
    (1, "tcpmux"),
    (7, "echo"),
    (9, "discard"),
    (11, "systat"),
    (13, "daytime"),
    (15, "netstat"),
    (17, "qotd"),
    (19, "chargen"),
    (20, "ftp-data"),
    (21, "ftp"),
    (22, "ssh"),
    (23, "telnet"),
    (25, "smtp"),
    (37, "time"),
    (42, "name"),
    (43, "nicname"),
    (53, "domain"),
    (69, "tftp"),
    (77, "priv-rjs"),
    (79, "finger"),
    (87, "ttylink"),
    (95, "supdup"),
    (101, "hostnames"),
    (102, "iso-tsap"),
    (103, "gppitnp"),
    (104, "acr-nema"),
    (109, "pop2"),
    (110, "pop3"),
    (111, "sunrpc"),
    (113, "auth"),
    (115, "sftp"),
    (117, "uucp-path"),
    (119, "nntp"),
    (123, "ntp"),
    (135, "epmap"),
    (137, "netbios-ns"),
    (139, "netbios-ssn"),
    (143, "imap"),
    (161, "snmp"),
    (179, "bgp"),
    (389, "ldap"),
    (427, "slp"),
    (465, "smtps"),
    (512, "exec"),
    (513, "login"),
    (514, "shell"),
    (515, "printer"),
    (526, "tempo"),
    (530, "courier"),
    (531, "chat"),
    (532, "netnews"),
    (540, "uucp"),
    (548, "afp"),
    (554, "rtsp"),
    (556, "remotefs"),
    (563, "nntps"),
    (587, "submission"),
    (601, "syslog-conn"),
    (636, "ldaps"),
    (989, "ftps-data"),
    (990, "ftps"),
    (993, "imaps"),
    (995, "pop3s"),
    (1719, "h323gatestat"),
    (1720, "h323hostcall"),
    (1723, "pptp"),
    (2049, "nfs"),
    (3659, "apple-sasl"),
    (4045, "lockd"),
    (4190, "sieve"),
    (5060, "sip"),
    (5061, "sips"),
    (6000, "x11"),
    (6566, "sane-port"),
    (6665, "irc"),
    (6666, "irc"),
    (6667, "irc"),
    (6668, "irc"),
    (6669, "irc"),
    (6697, "ircs"),
    (10080, "amanda"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortSpec {
    Fixed(u16),
    Auto,
}

impl std::fmt::Display for PortSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PortSpec::Fixed(p) => write!(f, "{p}"),
            PortSpec::Auto => write!(f, "auto"),
        }
    }
}

#[derive(Debug)]
pub struct BoundWebListener {
    pub listener: TcpListener,
    pub requested_port: Option<u16>,
    pub actual_port: u16,
    pub bind_ip: IpAddr,
}

#[derive(Debug)]
pub struct PortConflictError {
    pub requested_port: u16,
    pub suggested_port: Option<u16>,
}

impl std::fmt::Display for PortConflictError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.suggested_port {
            Some(alt) => write!(
                f,
                "Port {} is already in use by another process. Close the other application or run `protube --port {alt}` (or `protube --{alt}` / `protube --port auto`).",
                self.requested_port
            ),
            None => write!(
                f,
                "Port {} is already in use by another process. Run `protube --port auto` to pick an open port.",
                self.requested_port
            ),
        }
    }
}

impl std::error::Error for PortConflictError {}

pub fn is_browser_restricted_port(port: u16) -> Option<&'static str> {
    BROWSER_RESTRICTED_PORTS
        .binary_search_by_key(&port, |(p, _)| *p)
        .ok()
        .map(|idx| BROWSER_RESTRICTED_PORTS[idx].1)
}

pub fn validate_requested_port(port: u16) -> Result<()> {
    if port == 0 {
        bail!("Port 0 cannot be requested explicitly. Use `--port auto` for automatic OS port allocation.");
    }
    if let Some(svc) = is_browser_restricted_port(port) {
        bail!(
            "Port {port} is blocked by web browsers ({svc}, WHATWG Fetch Standard) and cannot be opened safely in a browser. Choose another port (such as --port 5050 or --port auto)."
        );
    }
    Ok(())
}

pub fn parse_port_spec(raw: &str) -> Result<PortSpec> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("Port value cannot be empty. Provide a TCP port (1-65535) or `auto`.");
    }
    if trimmed.eq_ignore_ascii_case("auto") {
        return Ok(PortSpec::Auto);
    }
    let parsed: i64 = trimmed.parse().map_err(|_| {
        anyhow::anyhow!("Invalid port '{trimmed}': expected a port number (1-65535) or `auto`.")
    })?;
    if parsed <= 0 || parsed > u16::MAX as i64 {
        bail!("Invalid port '{trimmed}': port must be an integer between 1 and 65535 (or `auto`).");
    }
    let port = parsed as u16;
    validate_requested_port(port)?;
    Ok(PortSpec::Fixed(port))
}

fn takes_external_value(flag: &str) -> bool {
    matches!(
        flag,
        "--pairing-code" | "--pin" | "--tls-cert" | "--tls-key"
    )
}

/// Preprocess CLI arguments to support `--<port>` shorthand (`protube --5173`, `protube --8080`)
/// while strictly rejecting malformed, negative, zero, out-of-range, duplicate, or conflicting
/// port specifications before clap parses arguments.
pub fn preprocess_cli_args<I, S>(args: I) -> Result<Vec<String>>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let raw: Vec<String> = args.into_iter().map(Into::into).collect();
    if raw.is_empty() {
        return Ok(raw);
    }

    let mut out = Vec::with_capacity(raw.len() + 2);
    out.push(raw[0].clone());

    let mut port_specs: Vec<String> = Vec::new();
    let mut after_double_dash = false;
    let mut i = 1usize;

    while i < raw.len() {
        let arg = &raw[i];
        if after_double_dash {
            out.push(arg.clone());
            i += 1;
            continue;
        }
        if arg == "--" {
            after_double_dash = true;
            out.push(arg.clone());
            i += 1;
            continue;
        }

        if takes_external_value(arg) {
            out.push(arg.clone());
            if i + 1 < raw.len() {
                out.push(raw[i + 1].clone());
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }

        if arg == "--port" || arg == "-p" {
            let Some(val) = raw.get(i + 1) else {
                bail!("Missing port value after '{arg}'. Provide a port (1-65535) or `auto`.");
            };
            let spec = parse_port_spec(val)?;
            port_specs.push(spec.to_string());
            out.push("--port".into());
            out.push(spec.to_string());
            i += 2;
            continue;
        }

        if let Some(val) = arg.strip_prefix("--port=") {
            let spec = parse_port_spec(val)?;
            port_specs.push(spec.to_string());
            out.push("--port".into());
            out.push(spec.to_string());
            i += 1;
            continue;
        }

        if let Some(rest) = arg.strip_prefix("-p") {
            if !rest.is_empty() {
                let raw_val = rest.strip_prefix('=').unwrap_or(rest);
                if rest.starts_with('=')
                    || rest
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_digit() || c == '-')
                    || rest.eq_ignore_ascii_case("auto")
                {
                    let spec = parse_port_spec(raw_val)?;
                    port_specs.push(spec.to_string());
                    out.push("--port".into());
                    out.push(spec.to_string());
                    i += 1;
                    continue;
                }
            }
        }

        if let Some(long_body) = arg.strip_prefix("--") {
            let looks_like_numeric_flag =
                long_body.chars().next().is_some_and(|c| c.is_ascii_digit())
                    || (long_body.starts_with('-')
                        && long_body[1..]
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_digit()));
            if looks_like_numeric_flag {
                let spec = parse_port_spec(long_body)?;
                port_specs.push(spec.to_string());
                out.push("--port".into());
                out.push(spec.to_string());
                i += 1;
                continue;
            }
        }

        out.push(arg.clone());
        i += 1;
    }

    if port_specs.len() > 1 {
        bail!(
            "Conflicting or duplicate port arguments specified ({}). Pass only one port flag.",
            port_specs.join(", ")
        );
    }

    Ok(out)
}

/// Bind an ephemeral OS-assigned TCP port, verifying the port is not browser-restricted
/// and retaining the bound listener directly to prevent check-then-bind race conditions.
pub async fn bind_auto_listener(
    bind_ip: IpAddr,
    requested_port: Option<u16>,
) -> Result<BoundWebListener> {
    let mut last_restricted = None;
    for _ in 0..MAX_AUTO_ALLOC_ATTEMPTS {
        let addr = SocketAddr::new(bind_ip, 0);
        let listener = TcpListener::bind(addr)
            .await
            .with_context(|| format!("Failed to allocate an ephemeral TCP port on {bind_ip}"))?;
        let port = listener.local_addr()?.port();
        if let Some(svc) = is_browser_restricted_port(port) {
            last_restricted = Some((port, svc));
            drop(listener);
            continue;
        }
        return Ok(BoundWebListener {
            listener,
            requested_port,
            actual_port: port,
            bind_ip,
        });
    }
    if let Some((port, svc)) = last_restricted {
        bail!(
            "Could not allocate an unrestricted port after {MAX_AUTO_ALLOC_ATTEMPTS} attempts (last OS-assigned port {port} is blocked by browsers: {svc})."
        );
    }
    bail!("Failed to allocate an available port after {MAX_AUTO_ALLOC_ATTEMPTS} attempts");
}

async fn find_available_alternative(bind_ip: IpAddr, requested: u16) -> Option<u16> {
    for offset in 1..=MAX_ALTERNATIVE_SCAN {
        let Some(candidate) = requested.checked_add(offset) else {
            break;
        };
        if is_browser_restricted_port(candidate).is_some() {
            continue;
        }
        if let Ok(probe) = TcpListener::bind(SocketAddr::new(bind_ip, candidate)).await {
            let port = probe
                .local_addr()
                .ok()
                .map(|a| a.port())
                .unwrap_or(candidate);
            drop(probe);
            return Some(port);
        }
    }
    bind_auto_listener(bind_ip, Some(requested))
        .await
        .ok()
        .map(|b| {
            let p = b.actual_port;
            drop(b.listener);
            p
        })
}

/// Validate and bind a requested port specification, returning the bound `TcpListener` directly.
/// When `interactive` is true and an explicitly requested port is occupied, prompts the user
/// to approve switching to a suggested open port. When `interactive` is false, returns an error
/// without modifying the requested port or terminating any occupying process.
pub async fn resolve_and_bind_listener(
    bind_ip: IpAddr,
    spec: PortSpec,
    interactive: bool,
) -> Result<BoundWebListener> {
    match spec {
        PortSpec::Auto => bind_auto_listener(bind_ip, None).await,
        PortSpec::Fixed(requested_port) => {
            validate_requested_port(requested_port)?;
            let addr = SocketAddr::new(bind_ip, requested_port);
            match TcpListener::bind(addr).await {
                Ok(listener) => Ok(BoundWebListener {
                    listener,
                    requested_port: Some(requested_port),
                    actual_port: requested_port,
                    bind_ip,
                }),
                Err(e) if e.kind() == ErrorKind::PermissionDenied => {
                    bail!(
                        "Permission denied binding port {requested_port} (ports below 1024 require elevated privileges; use an unprivileged port such as --port 5050 or --port auto)."
                    );
                }
                Err(e) if e.kind() == ErrorKind::AddrInUse => {
                    let suggested = find_available_alternative(bind_ip, requested_port).await;
                    let conflict = PortConflictError {
                        requested_port,
                        suggested_port: suggested,
                    };
                    if !interactive {
                        return Err(conflict.into());
                    }

                    eprintln!("\n  \x1b[33m!\x1b[0m Port {requested_port} is already in use by another application.");
                    let Some(alt) = suggested else {
                        return Err(conflict.into());
                    };
                    let approved = tokio::task::spawn_blocking(move || {
                        Confirm::with_theme(&ColorfulTheme::default())
                            .with_prompt(format!(
                                "Start ProTube Browser Studio on available port {alt} instead?"
                            ))
                            .default(true)
                            .interact()
                    })
                    .await
                    .ok()
                    .and_then(|r| r.ok())
                    .unwrap_or(false);

                    if !approved {
                        return Err(conflict.into());
                    }

                    match TcpListener::bind(SocketAddr::new(bind_ip, alt)).await {
                        Ok(listener) => Ok(BoundWebListener {
                            listener,
                            requested_port: Some(requested_port),
                            actual_port: alt,
                            bind_ip,
                        }),
                        Err(err) if err.kind() == ErrorKind::AddrInUse => {
                            bind_auto_listener(bind_ip, Some(requested_port)).await
                        }
                        Err(err) => {
                            Err(err).context(format!("Failed to bind alternative port {alt}"))
                        }
                    }
                }
                Err(e) => Err(e).with_context(|| format!("Failed to bind {addr}")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn test_shorthand_and_port_arg_parsing_and_conflicts() {
        // Normal CLI mode
        let cli_only = preprocess_cli_args(["protube"]).unwrap();
        assert_eq!(cli_only, vec!["protube"]);

        // Numeric shorthands normalize cleanly
        for p in ["5050", "5173", "8080", "9000"] {
            let res = preprocess_cli_args(["protube", &format!("--{p}")]).unwrap();
            assert_eq!(res, vec!["protube", "--port", p]);
        }

        // Auto allocation
        assert_eq!(
            preprocess_cli_args(["protube", "--port", "auto"]).unwrap(),
            vec!["protube", "--port", "auto"]
        );
        assert_eq!(
            preprocess_cli_args(["protube", "--port=auto"]).unwrap(),
            vec!["protube", "--port", "auto"]
        );

        // Unrelated flags and --doctor / --setup / --auto remain untouched
        assert_eq!(
            preprocess_cli_args(["protube", "--setup", "--auto"]).unwrap(),
            vec!["protube", "--setup", "--auto"]
        );
        assert_eq!(
            preprocess_cli_args(["protube", "--doctor", "--json"]).unwrap(),
            vec!["protube", "--doctor", "--json"]
        );

        // Reject invalid, zero, negative, out-of-range, browser-restricted, and conflicting flags
        for bad in [
            vec!["protube", "--0"],
            vec!["protube", "--65536"],
            vec!["protube", "---5"],
            vec!["protube", "--5050abc"],
            vec!["protube", "--6000"],
            vec!["protube", "--port", "0"],
            vec!["protube", "--port", "-5"],
            vec!["protube", "--port", "70000"],
            vec!["protube", "--port", "6000"],
            vec!["protube", "--port", "abc"],
            vec!["protube", "--5050", "--port", "8080"],
            vec!["protube", "--5050", "--8080"],
            vec!["protube", "--port", "5050", "--port", "5173"],
            vec!["protube", "--port"],
        ] {
            assert!(
                preprocess_cli_args(bad.clone()).is_err(),
                "expected error for {:?}",
                bad
            );
        }
    }

    #[test]
    fn test_whatwg_browser_restricted_ports() {
        assert!(is_browser_restricted_port(6000).is_some());
        assert!(is_browser_restricted_port(22).is_some());
        assert!(is_browser_restricted_port(5060).is_some());
        assert!(is_browser_restricted_port(10080).is_some());
        assert!(is_browser_restricted_port(5050).is_none());
        assert!(is_browser_restricted_port(5173).is_none());
        assert!(is_browser_restricted_port(8080).is_none());
        assert!(is_browser_restricted_port(9000).is_none());

        assert!(validate_requested_port(6000).is_err());
        assert!(validate_requested_port(0).is_err());
        assert!(validate_requested_port(5050).is_ok());
    }

    #[tokio::test]
    async fn test_auto_port_bind_and_occupied_port_non_interactive_rejection() {
        let loop_ip = IpAddr::V4(Ipv4Addr::LOCALHOST);

        // Auto allocation returns an unbound-before unrestricted listener on a valid port
        let bound_a = resolve_and_bind_listener(loop_ip, PortSpec::Auto, false)
            .await
            .unwrap();
        let bound_b = resolve_and_bind_listener(loop_ip, PortSpec::Auto, false)
            .await
            .unwrap();
        assert_ne!(bound_a.actual_port, bound_b.actual_port);
        assert!(is_browser_restricted_port(bound_a.actual_port).is_none());
        assert!(is_browser_restricted_port(bound_b.actual_port).is_none());

        // Attempting to bind bound_a's occupied port in non-interactive mode must fail cleanly with suggestion
        let err = resolve_and_bind_listener(loop_ip, PortSpec::Fixed(bound_a.actual_port), false)
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("already in use"));
        assert!(msg.contains(&bound_a.actual_port.to_string()));

        // Concurrent attempts to bind the exact same fixed port: at most one wins, others get Err
        drop(bound_b);
        for attempt in 0..8 {
            let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let target_port = probe.local_addr().unwrap().port();
            drop(probe);

            let (r1, r2) = tokio::join!(
                resolve_and_bind_listener(loop_ip, PortSpec::Fixed(target_port), false),
                resolve_and_bind_listener(loop_ip, PortSpec::Fixed(target_port), false),
            );
            // A released probe is not a reservation: another test/process may
            // claim it before either contender binds. Retry only that conflict.
            let both_conflicted = [&r1, &r2].iter().all(|r| {
                r.as_ref()
                    .err()
                    .is_some_and(|e| e.downcast_ref::<PortConflictError>().is_some())
            });
            if both_conflicted && attempt < 7 {
                continue;
            }
            let ok_count = usize::from(r1.is_ok()) + usize::from(r2.is_ok());
            assert_eq!(
                ok_count, 1,
                "exactly one concurrent binder must succeed: {r1:?}; {r2:?}"
            );

            // Releasing listener frees the port for subsequent bind
            drop(r1);
            drop(r2);
            let rebound = resolve_and_bind_listener(loop_ip, PortSpec::Fixed(target_port), false)
                .await
                .unwrap();
            assert_eq!(rebound.actual_port, target_port);
            break;
        }
    }
}

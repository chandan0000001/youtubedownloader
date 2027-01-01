# Security Policy

## Supported Versions

Only the latest published release of ProTube (`main` / `latest` / newest `v0.1.x` tag) receives security updates.

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities (such as SSRF bypasses, path traversal, LAN authentication/CSRF flaws, or sandbox escapes).

Instead, report vulnerabilities privately:
- **GitHub Security Advisories:** Use the repository's **Security → Advisories → Report a vulnerability** form.
- **Direct Developer Contact:** Telegram [`@coder_chandan`](https://t.me/coder_chandan)

Include:
- ProTube version (`protube --build-info`) and operating system
- Steps to reproduce or a minimal proof of concept
- Impact assessment (e.g., local-only vs. `--lan` remote exposure)

Never include personal `cookies.txt` files, `sessionid` tokens, or private credentials in reports.

## Security Model & Known Boundaries

ProTube's threat model, Linux `StrictOs` (`CLONE_NEWUSER | CLONE_NEWNET` + `Landlock` + `AF_UNIX` SSRF proxy) vs. Windows `ProxyCompatibility`, soft storage quota enforcement, and residual TOCTOU limitations are documented in [docs/ARCHITECTURE_AND_USAGE.md](docs/ARCHITECTURE_AND_USAGE.md).

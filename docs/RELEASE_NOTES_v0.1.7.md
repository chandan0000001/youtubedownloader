# ProTube v0.1.7 — unified application lifecycle

**Release candidate. Not published.** Final Linux/Windows artifact validation and owner production approval are required. Published v0.1.6 releases/tags are unchanged.

- Add native `--install`, `--install-info`, `--uninstall`, `--uninstall --dry-run`, and explicit `--uninstall --purge`, dispatched before downloader/database initialization.
- Centralize managed locations, bounded identity checks, untrusted manifest validation, operation/runtime locking, staging, rollback, legacy migration and narrow ownership-based removal. Retain backward-compatible script entry points.
- Add per-user Windows Installed Apps registration and embedded multi-resolution RGB ProTube icon/VERSIONINFO. No MSI/MSIX or paid signing requirement. Icon/checksum branding does not remove SmartScreen warnings.
- Distinguish file replacement from process activation. Terminal update outcomes report restart requirements, leave the old prompt loop, and offer a verified restart. Local browser users receive a persistent restart notice and active-job-protected restart; remote LAN lifecycle mutations remain forbidden.
- Preserve media, history/configuration/cookies by default and every shared system dependency. Purge is a confirmed allowlist, not recursive data deletion. Portable/source/package locations receive conservative manual-removal guidance.
- Expand installation/source/portable/uninstall and Instagram-authentication documentation; keep the independent product website separate from the downloader and application build.

The v0.1.6 engine, sandbox, storage reservations, adaptive watchdog, media extraction, dynamic ports, per-instance sessions, RGB terminal appearance and CI release/tag-promotion architecture remain in place. Stories, Highlights and profile-picture extraction remain deferred.

Verification results are reported from the exact candidate, not inherited from earlier pipelines. Native interactive Windows 11 icon/Installed Apps/terminal-handoff QA and native macOS QA require appropriate hosts. Windows helper cleanup can be deferred on filesystems that do not support deleting its running image; exact residual-file guidance is provided. No publisher signature or universal OS compatibility is claimed.

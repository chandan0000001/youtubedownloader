# v0.1.7 implementation recovery and validation audit

Audit date: 2026-12-13. **Candidate, not a production release.** Published stable remains v0.1.6. Production promotion requires successful full CircleCI validation and explicit owner approval.

## Recovery

The recovered branch was `feature/unified-application-lifecycle`, based on `f8aee4cf3aa65f17e1c9f35c1e2ed8116800c57236646ef3946fc73f3a6f982a`. Its implementation existed as unstaged modifications and new files, with no v0.1.7 commit or remote branch. Upstream main had not changed. Existing untracked `video-showcase/` assets were preserved and excluded from the candidate.

No reset, clean, destructive checkout, forced push, production merge or tag mutation was used. The engine under `crates/core/` and historical release notes were unchanged.

## Requirement checklist: recovered state and reviewed candidate

`IMPLEMENTED AND VERIFIED` below identifies the stated local/source/fixture evidence, not native verification on every operating system. Windows and macOS limits are explicit.

| Requirement | Recovered state | Reviewed status and evidence |
| --- | --- | --- |
| Native install/info/uninstall/dry-run/purge dispatch before engine initialization | Implemented, not committed | **IMPLEMENTED AND VERIFIED** on Linux. `crates/protube/src/lib.rs::run_from_cli`; `lifecycle/mod.rs::run_cli`. Executable tests `lifecycle_help_and_info_do_not_require_download_dependencies`, `incomplete_lifecycle_flags_are_rejected`, and disposable release CLI smoke tests. `--install-info` now emits one parseable JSON document. |
| Per-user installation, repeat execution, staging, identity, storage, rollback | Implemented; partial-copy cleanup gap | **IMPLEMENTED AND VERIFIED** on Linux. `Layout::install_with_options`, `inspect_binary`, `BinaryReplacement`; fresh/repeat install, failed integration rollback, newer-version preservation and staged-copy tests. Official-name files require local or pinned-release checksum/manifest checks; renamed/source files receive local identity checks, not publisher authentication. |
| PATH conflicts and registration | Scripts detected existing commands; native conflict reporting missing | **IMPLEMENTED AND VERIFIED** on Linux. `conflicting_commands` scans at most 256 PATH entries and reports at most eight other files without executing or modifying them. `write_shell_path`/`remove_shell_activation` have idempotence, quoting and preservation tests. Windows registration remains native-CI pending. |
| Script/direct/portable/source/legacy/custom/package mode detection | Implemented | **IMPLEMENTED AND VERIFIED** through Linux executable/source tests and `Layout::detect` source analysis. `install.sh`, `install.ps1`, `build.sh`, `build.ps1` delegate to native installation; older executables retain script fallback. Known package-location detection is conservative and is not a package-database ownership oracle. |
| Existing v0.1.6 migration | Implemented | **IMPLEMENTED AND VERIFIED** for unregistered managed-location migration with preserved history using the real candidate executable. Test fixture is an unregistered copy of the candidate, not an actual installed v0.1.6 Windows application. Native Windows v0.1.6 upgrade remains unverified. |
| ICO, PNG/SVG and Windows PE metadata | Artwork/resources and verification implemented | **IMPLEMENTED BUT UNVERIFIED** for the final Windows executable until CI. Source `resources/protube.rc`, `build.rs`; ICO sizes 16/24/32/48/64/128/256 verified locally. `.circleci/scripts/verify_windows_resources.py` checks PE resource groups/version fields; PowerShell fixtures inspect `FileVersionInfo` and extract the icon. Explorer/Search visuals require Windows desktop QA. Branding does not remove SmartScreen warnings. |
| Windows Installed Apps registry, per-user PATH, Settings uninstall | Implemented | **IMPLEMENTED BUT UNVERIFIED** natively here. `lifecycle/windows.rs::{register,unregister,restore_registration}`; HKCU registration includes DisplayName, DisplayVersion, DisplayIcon, InstallLocation, quoted UninstallString, publisher, URLs, size and flags. `windows_registry_registration_uses_isolated_scope_and_safe_quoting` runs only on Windows. |
| Optional Start Menu shortcut | Implemented | **IMPLEMENTED BUT UNVERIFIED** natively here. `windows_shortcut.rs::{create,snapshot,restore,remove}` uses COM, verifies existing target, and preserves unrelated shortcuts. Explicit `--install --start-menu` / PowerShell `-StartMenu`; no automatic portable registration. |
| Windows running-executable removal, locking and metadata refresh | Native helper and registry coordination implemented | **IMPLEMENTED BUT UNVERIFIED** for self-removal/handoff on a native desktop. `windows.rs::{schedule_uninstall,run_helper,wait_parent,delete_helper_image}` uses a private native helper, hash-bound fixed plan, 30-second wait and narrow removal. Locked-file tests and native registration tests are wired into Windows CI. Unsupported helper-image deletion yields exact deferred cleanup instructions. |
| Normal uninstall preserves media, data, supplied cookies, source trees, shared tools and directories | Implemented | **IMPLEMENTED AND VERIFIED** on Linux by real install/uninstall smoke and executable tests. `Layout::{uninstall,remove_owned}` has no package-manager uninstall or recursive repository/media removal. Shared tools are disposable sentinels, not real packages removed/reinstalled during testing. Windows PowerShell legacy preservation uses mocked PATH and disposable files. |
| Explicit purge, ownership manifests, symlink/reparse defenses | Implemented | **IMPLEMENTED AND VERIFIED** on Linux; Windows reparse runtime pending. `validate_manifest`, `ensure_plain_path`, `purge_files`, `read_json` reject arbitrary fields/paths/overrides and oversized metadata. Purge deletes only default SQLite files and the managed Instagram cookie copy after confirmation. Cache/source directories and media are deliberately not recursively deleted. |
| Concurrent lifecycle/active-instance safety | Implemented; parallel-test lock-release regression found | **IMPLEMENTED AND VERIFIED** on Linux. Operation/runtime locks, known legacy instance checks and active-runtime executable test. `LifecycleLock::drop` explicitly unlocks before closing; duplicated-handle regression test verifies release and subsequent exclusion. No safety check was removed to obtain a pass. |
| Dependency assistant/doctor command preservation | Existing implementation retained | **IMPLEMENTED AND VERIFIED** by existing dependency mock tests, CLI dispatch inspection and offline diagnostic smoke. `setup.rs::{run_setup_cli,run_doctor_cli}` and `core/dependencies.rs` are retained. Auto installation plans only missing/incompatible dependencies. Actual package installation is not run against the development host. Lifecycle info/removal require no media tools; skipped setup never claims runtime readiness. |
| Update verification, installation and restart-required outcome | Implemented | **IMPLEMENTED AND VERIFIED** through local update-service fixtures, checksum/smoke rollback tests and source analysis. `updater.rs::{run_update_cli,update_from_prebuilt_release,run_update_from_source}`; `lifecycle::{finish_update_publication,record_updated_binary,restart_state}`. Previous process stays old until restart; source instructions/cancellation do not report a completed update. Actual published v0.1.6-to-v0.1.7 upgrade cannot be tested before publication. |
| Restart, failure recovery, no update loop | Implemented | **IMPLEMENTED AND VERIFIED** through `verified_process_handoff_and_restart_failure_recovery`, hash/commit verification and lifecycle-argument rejection. `launch_verified_process` launches the checked executable only after resource release. Browser reconnection tests cover outages, wrong/old versions, active-job denial, bounded failure and same-version rebuild activation. A spawned process being accepted is not proof that every possible terminal/runtime environment stays healthy. |
| Browser notice, active-job protection, host-only restart | Implemented | **IMPLEMENTED AND VERIFIED** by HTTP security regression tests, frontend tests and source analysis. `web.rs::{api_lifecycle_status,api_request_restart,lifecycle_enqueue_gate}` and `ui/src/App.tsx`. Remote/LAN requests are forbidden even when authenticated. Enqueue/restart share a gate; active/queued jobs prevent restart. Full old-server/new-server interactive browser handoff remains unverified. |
| Current docs, source ZIP/portable explanation, SmartScreen, Instagram auth | Implemented | **IMPLEMENTED AND VERIFIED** by tracked Markdown inventory, current source comparison and local link checker. README, changelog, installation/architecture guides, new release/authentication guides, website lifecycle/auth routes. Browser profile-selection limitations and local-format versus live-auth distinction are explicit. No raw credentials are requested. Historical notes retain their versions. |
| Independent website and honest release availability | Implemented; latest light/motion steering applied | **IMPLEMENTED AND VERIFIED** by independent TypeScript/production build, lint/unit checks and route tests. `website/src/config.ts` keeps stable v0.1.6 and candidate v0.1.7 separate. Website-only/docs-only routing skips application jobs; no Cargo integration. Website visual refinements are secondary to lifecycle work. |
| Existing download/security/storage/dynamic-port behavior | Core preserved | **IMPLEMENTED AND VERIFIED** for unchanged source and existing deterministic workspace regressions. Core extractor, sandbox, Job Objects, storage/watchdog/staging/publication code is unchanged. Live YouTube/Instagram/X platform extraction is **unverified in this recovery audit**; controlled fixtures cannot guarantee third-party availability. Stories, Highlights and profile-picture extraction remain outside scope. |
| macOS native lifecycle/source behavior | Shared Unix path implemented | **IMPLEMENTED BUT UNVERIFIED** on macOS. No macOS host/toolchain or precompiled release asset is available. No universal OS claim is made. |
| Exact-commit Windows and full release artifact validation | Not run for recovered changes | **BLOCKED** until the remote candidate's pipelines run. Local success is not a substitute for Windows compilation/PowerShell execution or final artifact validation. Without an API token, the owner must trigger the single full validation-only workflow. |

## Corrections found during recovery

- Failed copied staging output is cleaned only after this operation successfully created it; existing files are never removed on `create_new` failure. Windows registration snapshot is taken before creating a staging copy.
- Failed updater publication cleans its own staged file. A failed create does not authorize deleting a pre-existing file.
- Explicit lock release fixes a parallel-process handle inheritance window; the deterministic duplicated-handle test protects it.
- Installation-info output is one JSON document rather than an info document followed by an unrelated dry-run outcome.
- Direct native installation now reports conflicting PATH commands while preserving them.
- Same-version rebuild browser reconnection requires the restart marker to clear; an unchanged version string alone cannot falsely indicate activation.
- Automatic pipeline #57 on the first pushed candidate found Windows E0106 in `RegistrationSnapshot`: winreg 0.56 requires `RegValue<'static>` for the owned buffers returned by `enum_values`. The narrow correction matches the dependency's actual iterator type; native Windows validation must pass before release. Linux checks cannot establish that Windows compilation passed.
- Pipeline #58 passed Windows compilation, then its real COM shortcut round-trip test rejected the application's own link. The comparison omitted Windows separator normalization (`bin/protube.exe` versus Shell's `bin\protube.exe`). Normalize equivalent separators alongside existing presentation/case normalization; extend the native test to ensure a different executable remains rejected and its link preserved. This is not permission to delete an unrelated shortcut.
- The Windows compatibility job collects all workspace target failures with `--no-fail-fast` while retaining a failing exit code. The PowerShell fixture confines the legacy uninstaller's already-absent exit to its invoked block so repeated-uninstall and final resource assertions all execute.
- Pipeline #59 passed Windows compilation, all 46 app unit tests (including COM shortcut ownership), six HTTP tests, 71 core unit tests, hardening and multiprocess targets. Two executable lifecycle tests failed: repeat installation and legacy migration incorrectly reported insufficient storage. Lifecycle preflight passed an existing EXE pathname to Windows' directory-based free-space API; query its parent directory instead. The conservative three-copy-plus-1-MiB requirement is unchanged; no quota guard is bypassed.
- A new controlled idle-server test reproduced missed browser restart at the two-second deadline. `tokio::select!` disabled the interval branch while the restart flag was false and did not reevaluate it without another accept/signal. Always poll the existing bounded interval, checking the flag inside its branch. The same listener test passes in about 0.16 seconds after the fix, without another connection or external shutdown signal.
- Keep global updater cleanup in the real application server entry point; the injected-engine/listener test API does not inspect or clean the developer's lifecycle data. An existing concurrent-bind test also exposed a released-probe race: a third binder can claim the port before both contenders. Its bounded retry accepts only two explicit address-conflict outcomes; all other errors or two successful binders still fail. Application port binding logic is unchanged.

## Validation boundaries

Each mandatory command is run separately with its own exit status and bounded timeout. Restricted-sandbox tests initially failed because loopback listeners were denied; the same controlled tests are run with loopback permission. The lock failure persisted outside that sandbox and was fixed separately rather than dismissed as an environment error.

Local evidence includes Rust formatting/Clippy/workspace tests, UI build/tests, independent website build/lint/tests, Python installer/routing/artifact tests, shell syntax, Markdown local links, release build/identity and disposable Linux lifecycle execution. Live system package changes, actual user removal and third-party load tests are not performed. PowerShell is not installed locally; Windows tests belong to native Windows CI. macOS remains unverified.

| Final local check | Observed result |
| --- | --- |
| `cargo fmt --all -- --check` | Passed |
| `cargo clippy --workspace --all-targets -- -D warnings` | Passed |
| `timeout --kill-after=10s 300s cargo test --workspace` | Final rerun: 159 passed — 47 app unit, 6 HTTP, 14 lifecycle executable, 1 idle-server restart, 80 core unit, 2 hardening, 9 multiprocess. Nested child output is not counted twice. |
| `npm --prefix ui run build` / `npm --prefix ui test` | Passed; three test files. Direct restart test execution confirms five behavior cases. |
| `npm --prefix website run build`, lint and unit tests | Passed; 12 unit tests. Existing lazy HLS chunk retains its size advisory; preview remains noindex without approved deployment URL. |
| Website Playwright | 69 initially passed; four failures corrected and all four passed on targeted rerun; two live-network tests intentionally skipped. Combined 73 passed, two skipped; not claimed as native Windows/Safari testing. |
| Python CI/installer tests | 31 passed; mocked release/package transports clearly separated from native execution. |
| Shell syntax / Markdown local links | Passed; external URL/anchor availability is not a local-link assertion. |
| `cargo build --release --locked` | Passed; executable reports v0.1.7. Embedded SHA is rechecked after commit. |
| Release `--version`, `--build-info`, `--help`, `--doctor --json`, `--install-info` | All exit zero in isolated HOME; diagnostics find all six tools/components installed on this host, and both JSON reports parse. No database initialized by these diagnostics. |
| Dependency-free lifecycle smoke | Real release CLI installed with empty PATH, warned about missing runtime tools, dry-ran, then accepted real PTY confirmations for normal uninstall and explicit purge. Media, shared-tool sentinels, source executable and original profile content remained. |
| Distribution runtime smoke | Real shell bootstrap and native candidate handoff/repeat succeeded with mocked release transport, without mocking subprocess identity or filesystem installation. Official-name direct installation verified real hash/manifest sidecars. Corrupt metadata was rejected while the existing installation remained unchanged. |

The exact final candidate SHA, remote SHA and pipeline results must be reported after commit/push. The pre-commit binary embeds the baseline SHA and is rebuilt after committing to verify candidate identity. No v0.1.7 production binary, rolling tag or permanent tag is published by this audit.

## Native Windows desktop follow-up

Using the exact candidate artifact on a disposable Windows 11 VM, inspect `--version` and `--build-info`, install with `--install --start-menu`, inspect `--install-info` and HKCU registration, verify File Explorer/Search/Installed Apps branding, exercise Settings uninstall and verify actual executable removal after process exit. Preserve media/settings/shared dependencies. Reinstall and dry-run before any explicitly confirmed purge. Do not treat automated registry/resource tests as interactive desktop verification.

## Full validation gate

Trigger branch `feature/unified-application-lifecycle` at the reported remote candidate commit, with `validation_only=true`, `validate_windows=false`, `force_release=false`. Expected jobs: setup-pipeline, ci-tests, build-linux, build-windows, verify-artifacts. No publish-release job may execute. Do not merge main or publish v0.1.7 without a successful full validation and explicit production approval.

## Pipeline #61 Windows release follow-up

Pipeline #60 passed compatibility on `8770d496a84583dcf8d8f7408800976d27b22b71cf877848a7439afd14976315`. Full validation #61 then failed job `build-windows #216`; Linux build #217 and tests #218 passed, and artifact verification #219 did not execute. Production remained v0.1.6.

The complete #216 step logs were retrieved. The release compilation and embedded-commit check **passed**, followed by the PowerShell install/repeat/invalid-checksum/failed-upgrade/uninstall-preservation fixtures and actual VERSIONINFO/icon extraction. The failing command was the next command in **Verify Windows installer fixtures**:

```powershell
cargo test --release -p protube --lib lifecycle -- --test-threads=1
```

It selected GNU Windows support libraries and failed before any Rust test body ran:

```text
error: error calling dlltool 'dlltool.exe': program not found
error: could not compile `getrandom` (lib) due to 1 previous error
error: could not compile `windows-sys` (lib) due to 1 previous error
Native Windows lifecycle unit tests failed
Exited with code exit status 1
```

Cargo compilation failed, then the existing PowerShell exit-code guard threw and exited 1. This was not an icon, registry or application lifecycle test assertion failure. The exact pre-fix Cargo executable pathname was not logged; the GNU target is evidenced by the downloaded `windows_x86_64_gnu` libraries and `dlltool.exe` diagnostic.

The successful compatibility Rust step and release-build Rust step explicitly prepended `C:\cargo\bin`. The subsequent fixture/test step started a fresh PowerShell process and omitted that selection. CircleCI does not preserve step-local `$env:Path` assignments across processes; `CARGO_HOME` and `RUSTUP_HOME` alone do not select the `cargo` command on PATH. The unguarded bare Cargo command consequently selected a GNU context instead of the provisioned MSVC context.

The correction dot-sources `.circleci/scripts/windows_rust_context.ps1` in every Windows Rust step, explicitly selects `stable-x86_64-pc-windows-msvc`, verifies Cargo/Rustc/Rustup command paths and `rustc -vV` host, and asserts that installer fixtures preserve that context. Provisioning also selects the exact MSVC stable toolchain. No GNU binutils installation, application-code change, disabled test, skipped resource assertion or artifact-verification bypass is involved.

Regression coverage consists of three Python routing/cross-step contract tests and a separate native Windows compatibility step. The native step rejects a PATH-shadowed Cargo command and GNU selector, restores the real context, runs the actual installer/resource fixtures, rechecks context, and compiles/links/runs an offline, dependency-free **release-mode** Rust test asserting Windows x86_64 MSVC. Its Cargo child has a 120-second deadline. This tests the fresh-step and fixture-to-release-test boundary without building a second full application release in compatibility CI. Full application release-profile lifecycle tests remain mandatory in `build-windows`.

### Measured CI duration

| Pipeline #60 step | Windows #213 | Linux #214 |
| --- | --- | --- |
| Toolchain/system provisioning | 85.961 s | 40.616 s combined system/Rust steps |
| Embedded UI build | 33.656 s | 7.921 s |
| Cargo cache restore | 51.599 s, fallback 1.7 GiB after exact-key miss | 52.091 s, exact-key 2.2 GiB |
| Rust check compilation | 42.18 s within Rust step | Clippy step 8.072 s |
| Test compilation | 99 s within Rust step | 36.37 s within test step |
| Lifecycle executable tests | 73.75 s | 319.87 s |
| Whole Rust step | 243.590 s | 376.434 s |
| Cargo cache save | 315.579 s, 2.1 GiB archive uploaded | 0.100 s, existing key |

Windows cache archiving/upload alone consumed about 43% of its 12m18s job, dominating the 12m25s pipeline critical path. The Linux executable lifecycle fixtures repeatedly copy, hash and launch the real debug executable; that suite consumed about 85% of its Rust test step. All completed, rather than hanging. Debug test compilation after `cargo check` produces executable object code in addition to check metadata, so it is not simply a duplicate release build. No standalone website build ran; the required embedded `ui/` build ran once per platform.

In #216 the release cache exact key missed and a 307-MiB fallback was restored in 14.753 seconds. Release compilation reported 151 seconds inside a 236.884-second build/identity/packaging step; that leaves about 86 seconds for the remaining commands collectively, including the existing PowerShell embedded-SHA byte scan. Logs do not separately time each of those commands or Windows resource compilation, so no precise resource/scanner duration is claimed. The failed post-fixture step lasted 20.841 seconds and began unnecessary GNU dependency compilation because of the context drift.

Cache layout, dynamic routing architecture, parallel packaging, serialized publication and tag artifact reuse remain unchanged. The only added native work is the targeted fresh-step regression. Windows desktop self-uninstall/appearance and final release-asset verification remain separate from this context regression and must not be reported as passed merely because compatibility is green.

## Production release outcome — December 13, 2026

The earlier entries above are a historical candidate audit. Full validation #63 passed on `5cca2c3cfbb7dffe43a1d31801089bbfd6a4bdfd202291395c795a6e09ead29b`. Production #64 built the identical application tree at merge commit `070319108fdd030b400bbdfa19105ad7d74e17f8be6a7916797e91906156e594`; native Windows release-profile tests and PE icon/version verification passed. Rolling latest and permanent v0.1.7 are published with matching binaries/checksums through artifact reuse. Published v0.1.6 update discovery reports v0.1.7. Current docs and website now describe the published release. Interactive Windows 11 desktop visuals/self-removal, full interactive browser handoff, native macOS and live media-platform extraction remain separate runtime limitations.

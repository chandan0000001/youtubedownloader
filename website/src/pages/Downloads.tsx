import { ResponsiveTable } from "../components/ResponsiveTable";
import { Link, useParams } from "react-router-dom";
import {
  Apple,
  ArrowDownToLine,
  ArrowRight,
  Check,
  ExternalLink,
  Monitor,
  RefreshCw,
  TerminalSquare,
} from "lucide-react";
import { Command } from "../components/Command";
import { RouteVisual } from "../components/RouteVisual";
import { Meta } from "../components/Meta";
import { Requirements } from "../components/Requirements";
import { IntegrityGuide } from "../components/IntegrityGuide";
import { MotionIllustration } from "../components/MotionIllustration";
import { usePageMotion } from "../hooks/usePageMotion";
import { External } from "../App";
import type { ReleaseState } from "../App";
import { installLinux, installWindows, sourceBuild } from "../config";
import { suggestedOS } from "../release";
import { lazy, Suspense, useRef, useState } from "react";
const ReleaseNotes = lazy(() => import("../components/ReleaseNotes"));

const manualPlans: Record<string, string> = {
  Arch: "sudo pacman -S --needed -- deno ffmpeg gallery-dl yt-dlp yt-dlp-ejs",
  Fedora:
    "sudo dnf install -y -- ffmpeg gallery-dl yt-dlp\n# Deno and local EJS may require official release installation.",
  "Ubuntu / Debian":
    "sudo apt-get update\nsudo apt-get install -y -- ffmpeg yt-dlp\n# Verify yt-dlp and gallery-dl (>= 1.32.20 via pipx if distro is older); install Deno and local EJS separately if needed.",
  openSUSE:
    "sudo zypper install -y -- deno ffmpeg gallery-dl yt-dlp\n# Verify local EJS and gallery-dl >= 1.32.20; package versions depend on your repositories.",
};
const platforms = [
  {
    id: "linux",
    title: "Linux",
    subtitle: "For the terminal at home.",
    Icon: TerminalSquare,
    detail: "x86_64 · Precompiled binary",
    link: "Linux installation",
  },
  {
    id: "windows",
    title: "Windows",
    subtitle: "A studio for your desktop.",
    Icon: Monitor,
    detail: "Windows x86_64 · Precompiled binary",
    link: "Windows installation",
  },
  {
    id: "macos",
    title: "macOS",
    subtitle: "Build it your way.",
    Icon: Apple,
    detail: "Source build · Native QA pending",
    link: "macOS source guide",
  },
];
export default function Downloads({ state }: { state: ReleaseState }) {
  const { platform } = useParams();
  const root = useRef<HTMLDivElement>(null);
  usePageMotion(root, platform || "download");
  const [distro, setDistro] = useState("Arch");
  const [notesOpen, setNotesOpen] = useState(false);
  const suggestion = suggestedOS(navigator.userAgent);
  const { release, status, retry } = state;
  const selected = platforms.find((p) => p.id === platform);
  if (platform && !selected)
    return (
      <div className="container error-page">
        <Meta
          title="Platform not found"
          description="Choose a supported ProTube platform."
          noindex
        />
        <h1 tabIndex={-1}>Platform not found</h1>
        <Link to="/download" className="button primary">
          Choose a platform
        </Link>
      </div>
    );
  const asset = release.assets.find(
    (a) =>
      a.name ===
      (platform === "windows"
        ? "protube-windows-x86_64.exe"
        : "protube-linux-x86_64"),
  );
  return (
    <div
      className={"container download-page download-" + (platform || "overview")}
      ref={root}
    >
      <Meta
        title={selected ? "Download for " + selected.title : "Download ProTube"}
        description="Choose the verified ProTube installation path for Linux or Windows. Read requirements, setup steps, and macOS source-build limitations."
      />
      <div className="download-hero">
        <div className="page-intro" data-page-title>
          <h1 tabIndex={-1}>
            {selected ? (
              <>
                ProTube for{" "}
                <span className="page-accent">{selected.title}.</span>
              </>
            ) : (
              <>
                Your machine.
                <br />
                <span className="page-accent">Your ProTube.</span>
              </>
            )}
          </h1>
          <p>
            {selected
              ? "An installation path that fits your system, with the details in plain sight."
              : "Choose a platform to get started. The installation assistant handles verification and helps you set up the tools you need."}
          </p>
          <Link
            className="text-link download-lifecycle-link"
            to="/docs/lifecycle"
          >
            Install once. Stay in control. <ArrowRight size={17} />
          </Link>
        </div>
        <div className="distribution-art" data-page-art>
          {platform === "macos" ? (
            <div className="source-art">
              <Apple size={65} />
              <strong>Build it your way.</strong>
              <span>macOS · source only · native QA pending</span>
              <code>bash build.sh</code>
            </div>
          ) : (
            <MotionIllustration
              platform={selected?.title || "Linux + Windows"}
            />
          )}
        </div>
      </div>
      <div className="release-status" role="status">
        <span className="status-dot" />
        <strong>{release.version}</strong>
        <span>
          Stable release ·{" "}
          {new Date(release.published_at).toLocaleDateString("en", {
            month: "short",
            day: "numeric",
            year: "numeric",
            timeZone: "UTC",
          })}
        </span>
        <span className="release-source">
          {status === "loading"
            ? "Checking GitHub…"
            : status === "fallback"
              ? "Verified v0.1.10 snapshot · GitHub unavailable"
              : status === "cached"
                ? "Cached GitHub release · up to 1 hour old"
                : "Published on GitHub"}
        </span>
        <button
          className="icon-button"
          aria-label="Refresh release information"
          onClick={retry}
        >
          <RefreshCw size={15} />
        </button>
      </div>
      {!platform ? (
        <>
          <div className="platform-grid">
            {platforms.map(({ id, title, subtitle, Icon, detail, link }) => (
              <article
                key={id}
                data-platform={id}
                className={
                  "platform-card " + (suggestion === id ? "suggested" : "")
                }
              >
                <div className="platform-card-top">
                  <Icon size={36} />
                  {suggestion === id && (
                    <span className="suggestion">Suggested for you</span>
                  )}
                </div>
                <h2>{title}</h2>
                <p>{subtitle}</p>
                <span className="platform-detail">{detail}</span>
                <p className="platform-method">
                  {id === "linux"
                    ? "Bash installer or direct binary"
                    : id === "windows"
                      ? "PowerShell or direct EXE installation"
                      : "Tagged source + your local toolchain"}
                </p>
                <Link
                  className={
                    "button " + (suggestion === id ? "primary" : "secondary")
                  }
                  to={"/download/" + id}
                >
                  {link}
                  <ArrowRight size={16} />
                </Link>
              </article>
            ))}
          </div>
          <p className="small-note">
            The suggestion uses your browser’s existing user-agent string.
            Select any platform manually. ARM and macOS binaries are currently
            unavailable.
          </p>
          <RouteVisual kind="chuunibyou" wide />
          <section className="platform-support">
            <h2>What’s supported today.</h2>
            <ResponsiveTable
              label="ProTube platform support"
              columns={["System", "Distribution", "Validation boundary"]}
              rows={[
                [
                  "Linux x86_64",
                  "Official precompiled binary",
                  "Arch live smoke checks and Linux release CI. Pacman, DNF, APT and Zypper setup adapters; repository versions vary.",
                ],
                [
                  "Windows 11 x64",
                  "Official precompiled .exe",
                  "Cross-platform release CI and Windows compatibility tests. Interactive installer QA is pending.",
                ],
                [
                  "macOS · Intel / Apple Silicon",
                  "Source build only",
                  "No official binary; native runtime validation pending. Homebrew setup adapter exists.",
                ],
                [
                  "Linux ARM / other systems",
                  "No published binary",
                  "Build from source only where supported; no native compatibility guarantee.",
                ],
              ]}
            />
            <p className="support-limit">
              A setup adapter is not a guarantee that every distribution
              repository supplies compatible dependency versions. Review doctor
              results and the generated plan on your own host.
            </p>
          </section>
          <Requirements />
          <section className="download-explainer">
            <h2>
              Install the app.
              <br />
              Keep the toolchain optional.
            </h2>
            <div>
              <p>
                The precompiled application includes the browser interface.
                Binary installation does not require Rust, Cargo, Node.js, npm,
                CMake, or Visual Studio Build Tools.
              </p>
              <p>
                yt-dlp and FFmpeg/FFprobe handle extraction and processing. Full
                YouTube JavaScript challenges need Deno and matching local EJS,
                while Instagram carousel fallback uses optional gallery-dl
                (&gt;= 1.32.20). YouTube support also needs Deno and matching
                local EJS components.
              </p>
              <Link className="text-link" to="/docs/installation">
                Understand installation and setup <ArrowRight size={16} />
              </Link>
            </div>
          </section>
        </>
      ) : (
        <div className="guide-layout">
          <aside className="guide-aside">
            <p className="tiny-label">CHOOSE YOUR PLATFORM</p>
            {platforms.map((p) => (
              <Link
                className={platform === p.id ? "selected" : ""}
                to={"/download/" + p.id}
                key={p.id}
              >
                <p.Icon size={18} />
                {p.title}
                <ArrowRight size={14} />
              </Link>
            ))}
            <Link to="/docs/troubleshooting">Need a hand?</Link>
          </aside>
          <article className="guide-article">
            {platform === "macos" ? (
              <>
                <div className="notice">
                  <strong>Source builds only</strong>
                  <p>
                    No official precompiled macOS asset is published. Native
                    macOS runtime validation remains pending. The Unix source
                    builder may require manual toolchain and dependency setup.
                  </p>
                </div>
                <h2>Build from the tagged source</h2>
                <p>
                  Use a compatible Rust toolchain, Node.js/npm, CMake, a C/C++
                  compiler, and Git. You also need yt-dlp, FFmpeg/FFprobe, Deno
                  and matching local EJS for full functionality.
                </p>
                <Command
                  code={sourceBuild}
                  expected="A compiled executable is copied to ~/.local/bin."
                  explanation="Builds the Rust application and the embedded browser UI from the v0.1.10 checkout. The script's automatic system-package bootstrap primarily covers Arch. Install macOS prerequisites manually."
                />
                <p>
                  The setup assistant includes a Homebrew adapter. Repository
                  support for source builds does not establish native macOS
                  validation.
                </p>
                <Link className="text-link" to="/docs/installation">
                  Source-build requirements <ArrowRight size={16} />
                </Link>
              </>
            ) : (
              <>
                <section>
                  <h2>
                    <span className="step-index">01</span>
                    {platform === "linux"
                      ? "Linux x86_64, ready to go."
                      : "Windows x86_64, with PowerShell."}
                  </h2>
                  <p>
                    {platform === "linux"
                      ? "Use a compatible GNU/Linux x86_64 host. The installer uses Python 3 for HTTPS, manifest parsing, and checksum verification. The commands below also use Bash, curl and less. Run it as your normal user."
                      : "On Windows 11 x64, open Windows Terminal or PowerShell as your normal user. The binary installer does not require a compiler toolchain or a system-wide execution-policy change. Interactive Windows 11 installer QA remains pending in the release documentation."}
                  </p>
                  {platform === "linux" && (
                    <>
                      <div
                        className="segmented"
                        role="group"
                        aria-label="Linux distribution"
                      >
                        {["Arch", "Fedora", "Ubuntu / Debian", "openSUSE"].map(
                          (d) => (
                            <button
                              key={d}
                              aria-pressed={distro === d}
                              onClick={() => setDistro(d)}
                            >
                              {d}
                            </button>
                          ),
                        )}
                      </div>
                      <p className="distro-note">
                        <strong>{distro}</strong> · The native setup adapter
                        uses{" "}
                        {
                          (
                            {
                              Arch: "pacman",
                              Fedora: "dnf",
                              "Ubuntu / Debian": "apt-get",
                              openSUSE: "zypper",
                            } as Record<string, string>
                          )[distro]
                        }
                        . Package availability and versions depend on enabled
                        repositories. Review the generated plan before
                        authorizing installation.
                      </p>
                      <details className="manual-example">
                        <summary>Manual package example for {distro}</summary>
                        <p>
                          This is the full missing-dependency example from the
                          v0.1.10 adapter. Use{" "}
                          <code>protube setup --manual</code> for the plan
                          specific to your installed tools.
                        </p>
                        <Command code={manualPlans[distro]} />
                        <p>
                          Fedora may need full codecs from RPM Fusion. Fedora
                          and Debian/Ubuntu may require a separate official Deno
                          release. Distribution yt-dlp packages can be too old
                          or lack local EJS. Recheck with doctor.
                        </p>
                        <div className="inline-links">
                          <External href="https://github.com/yt-dlp/yt-dlp/releases">
                            Official yt-dlp releases ↗
                          </External>
                          <External href="https://github.com/denoland/deno/releases">
                            Official Deno releases ↗
                          </External>
                          <External href="https://github.com/yt-dlp/yt-dlp/wiki/EJS">
                            Local EJS guidance ↗
                          </External>
                        </div>
                      </details>
                    </>
                  )}
                  {platform === "windows" && (
                    <details className="manual-example">
                      <summary>Manual WinGet package examples</summary>
                      <p>
                        Install only the missing or incompatible tools from your
                        diagnostic report. Gyan.FFmpeg supplies both FFmpeg and
                        FFprobe.
                      </p>
                      <Command
                        shell="PowerShell"
                        code={
                          "winget install --id yt-dlp.yt-dlp --exact\nwinget install --id Gyan.FFmpeg --exact\nwinget install --id DenoLand.Deno --exact\nwinget install --id mikf.gallery-dl --exact"
                        }
                      />
                      <p>
                        Use the official bundled yt-dlp distribution for EJS and
                        recheck actual executable availability after PATH
                        refresh.
                      </p>
                    </details>
                  )}
                </section>
                <Requirements />
                <section>
                  <h2>
                    <span className="step-index">02</span>The recommended
                    installation.
                  </h2>
                  <p>
                    These instructions are verified against the v0.1.10 scripts.
                    The assistant stages the binary, verifies SHA-256 and
                    manifest identity, then checks requirements before replacing
                    the application.
                  </p>
                  <Command
                    code={platform === "linux" ? installLinux : installWindows}
                    shell={platform === "linux" ? "bash" : "PowerShell"}
                    explanation="Downloads the installer from the v0.1.10 source tag, lets you inspect it, then selects the matching v0.1.10 release."
                    expected="The verified executable installs into your user-local application directory."
                  />
                  <p className="small-note">
                    {platform === "linux"
                      ? "Installed to ~/.local/bin/protube. If that directory is missing from PATH, follow the exact line printed by the installer."
                      : "Installed to %LOCALAPPDATA%\\ProTube\\bin. The installer adds its dedicated user PATH entry once. Setup refreshes the running process PATH after WinGet changes."}
                  </p>
                </section>
                <section>
                  <h2>
                    <span className="step-index">03</span>Automatic, with your
                    approval.
                  </h2>
                  <p>
                    Auto Setup shows the missing-only plan, requests consent and
                    elevation where needed, then rechecks actual executables.
                    Manual Setup prints platform-specific commands and official
                    links. Compatible installed tools are reused.
                  </p>
                  <Command
                    code={
                      "protube setup\nprotube setup --auto\nprotube setup --manual"
                    }
                    shell={platform === "linux" ? "bash" : "PowerShell"}
                    expected="A dependency report and the setup mode you selected."
                  />
                  <p>
                    For consent at installation time, use{" "}
                    {platform === "linux" ? (
                      <code>bash install.sh --auto --version v0.1.10</code>
                    ) : (
                      <code>.\install.ps1 -Auto -Version v0.1.10</code>
                    )}
                    . Deno alone does not establish local EJS availability.
                  </p>
                </section>
                <section>
                  <h2>
                    <span className="step-index">04</span>Meet your local
                    studio.
                  </h2>
                  <Command
                    code={
                      "protube --version\nprotube --build-info\nprotube --doctor\nprotube\n# Or launch the local browser interface on default or custom ports\nprotube --port 5050\nprotube --5173\nprotube --port auto"
                    }
                    shell={platform === "linux" ? "bash" : "PowerShell"}
                    expected="Version and build identity, local dependency results, then your chosen interface."
                  />
                  <Link className="text-link" to="/docs/cli">
                    Terminal quick start <ArrowRight size={16} />
                  </Link>
                </section>
                <section>
                  <h2>Update or uninstall</h2>
                  <Command
                    code={"protube --check-update\nprotube update"}
                    shell={platform === "linux" ? "bash" : "PowerShell"}
                  />
                  <p>
                    Removal preserves downloaded media, settings, history,
                    cookies and shared tools.
                  </p>
                  <Link className="text-link" to="/docs/uninstall">
                    Safe uninstall instructions <ArrowRight size={16} />
                  </Link>
                </section>
              </>
            )}
            <RouteVisual
              kind={
                platform === "linux"
                  ? "lonely"
                  : platform === "windows"
                    ? "spoiler"
                    : "chuunibyou"
              }
              wide
            />
          </article>
        </div>
      )}
      <section className="release-assets">
        <div>
          <h2>Release files, in the open.</h2>
          <p>
            Direct binaries need the runtime dependencies.
            <br />
            The installer provides verification and setup assistance.
          </p>
          <External href={release.html_url} className="text-link">
            Full release notes <ExternalLink size={15} />
          </External>
        </div>
        <div className="asset-list">
          {release.assets.map((a) => (
            <External
              className="asset-row"
              href={a.browser_download_url}
              key={a.name}
            >
              <span>
                <ArrowDownToLine size={18} />
                {a.name}
              </span>
              <small>
                {a.size > 1048576
                  ? (a.size / 1048576).toFixed(1) + " MiB"
                  : (a.size / 1024).toFixed(1) + " KiB"}
              </small>
              <ArrowRight size={17} />
            </External>
          ))}
        </div>
      </section>
      <IntegrityGuide />
      <details
        className="published-notes"
        onToggle={(event) => setNotesOpen(event.currentTarget.open)}
      >
        <summary>Read {release.version} release notes</summary>
        {notesOpen && (
          <Suspense
            fallback={
              <p className="notes-loading" role="status">
                Opening release notes…
              </p>
            }
          >
            <ReleaseNotes body={release.body} />
          </Suspense>
        )}
      </details>
      {platform && platform !== "macos" && asset && (
        <p className="small-note">
          <Check size={14} /> Selected platform asset · {asset.name}. Verify it
          against the checksums and manifest before executing a direct download.
        </p>
      )}
      <p className="small-note">
        Integrity files are hosted with the binaries. They are not independent
        publisher signatures.{" "}
        <Link to="/security">Read the security boundaries.</Link>
      </p>
    </div>
  );
}

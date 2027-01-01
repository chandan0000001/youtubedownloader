import { useLocation, Link } from "react-router-dom";
import { useRef } from "react";
import {
  ArrowRight,
  Bug,
  Github,
  Send,
  ShieldCheck,
  FileText,
  MessageCircle,
  LockKeyhole,
  GitBranch,
} from "lucide-react";
import { usePageMotion } from "../hooks/usePageMotion";
import { MotionIllustration } from "../components/MotionIllustration";
import { Meta } from "../components/Meta";
import { Command } from "../components/Command";
import { SupportProject } from "../components/SupportProject";
import { RouteVisual, type RouteVisualKind } from "../components/RouteVisual";
import { External } from "../App";
import { REPO, TELEGRAM } from "../config";
import type { Release } from "../release";
const changes = [
  [
    "0.1.10",
    "Speedups, multi-arch packaging, and governance.",
    [
      "Replaced per-chunk .part files and sequential merge copies with pre-allocated zero-copy positional offset writes (write_at on Unix / seek_write on Windows) and tuned chunked/fragmented downloads (24 MiB threshold, 4 MiB chunks, 8 workers).",
      "Added Linux aarch64 (aarch64-unknown-linux-gnu) builds, packaged .tar.gz/.zip archives, checksums.txt / SHA256SUMS, and website CI validation.",
      "Added LICENSE (MIT), SECURITY.md, CONTRIBUTING.md, CODE_OF_CONDUCT.md, and split oversized Rust and React modules.",
    ],
  ],
  [
    "0.1.9",
    "Reddit Downloader and modular architecture.",
    [
      "Added native Reddit Downloader supporting images, videos, multi-image galleries, and /s/ share URLs with clean non-media post rejection.",
      "Reorganized crates/core and crates/protube into domain-based modules with integration tests extracted to crates/*/tests/.",
      "Verified live downloads across YouTube Shorts (1080p video + MP3 audio), Instagram (/share/ and /p/ video), X status videos, and Reddit.",
    ],
  ],
  [
    "0.1.8",
    "YouTube Shorts 1080p and large metadata.",
    [
      "Raised bounded subprocess JSON metadata stdout cap (MAX_STDOUT_BYTES) from 8 MiB to 64 MiB so rich YouTube Shorts and multi-track dumps never truncate.",
      "Fixed portrait / Shorts video selection (width<=H when aspect_ratio<1 before landscape height<=H) so 1080p Shorts download at full 1080x1920 instead of downgrading to 480p.",
      "Preserves the v0.1.7 native lifecycle manager, Windows Installed Apps/PE icon branding, and v0.1.6 Instagram engine + dynamic ports.",
    ],
  ],
  [
    "0.1.7",
    "Unified application lifecycle.",
    [
      "Native installation information, per-user ownership, safe removal/purge and legacy migration.",
      "Windows Installed Apps/PE icon branding and explicit installed-versus-running restart behavior.",
      "The existing downloader is preserved. Linux and Windows release artifacts passed full validation.",
    ],
  ],
  [
    "0.1.6",
    "Instagram media engine and dynamic ports.",
    [
      "Hybrid Instagram extraction engine (native Polaris/embed + sandboxed gallery-dl >= 1.32.20 + yt-dlp), canonical /share/ link resolution, full carousel downloads with per-item Retry Failed, and isolated Instagram cookie settings.",
      "Dynamic CLI port flags (--port <PORT|auto> and --5050/--5173 shorthand), WHATWG restricted-port blocking (e.g. 6000), atomic TCP bind, and port/instance-scoped session cookies (protube_session_<port>) + Host/Origin enforcement.",
      "Extended protube setup, --doctor, installers, and Settings Dependency Manager for gallery-dl >= 1.32.20 without blocking YouTube or X.",
    ],
  ],
  [
    "0.1.5",
    "One assistant. A clearer setup.",
    [
      "Unified native dependency setup with Auto, Manual, Recheck, Skip and Quit.",
      "Real dependency states, Windows PATH refresh, setup locking and browser dependency management.",
      "First-launch and update integration, plus release dependency metadata.",
    ],
  ],
  [
    "0.1.4",
    "A more considered terminal experience.",
    [
      "Progress events from stdout and stderr, indeterminate conversion stages and final publication reporting.",
      "Friendly Windows path display, Hidden staging and verified binary installers.",
      "Asynchronous update discovery and clickable developer contact.",
    ],
  ],
  [
    "0.1.3",
    "Storage and sandbox foundations.",
    [
      "Cross-process atomic reservations, private staging and adaptive storage monitoring.",
      "Linux namespaces, Landlock and AF_UNIX proxy bridging where supported.",
      "Windows ProxyCompatibility reporting and disk-full resilience.",
    ],
  ],
  [
    "0.1.2",
    "Tighter boundaries.",
    [
      "Filesystem containment, bounded metadata and URL/source validation.",
      "SSRF proxy, chunk range verification and transfer-aware retention.",
      "Browser inspection cancellation for stale requests.",
    ],
  ],
  [
    "0.1.1",
    "Color and release discovery.",
    [
      "RGB terminal palettes and plain-text fallbacks.",
      "Verified staged updates with rollback and skip persistence.",
    ],
  ],
  [
    "0.1.0",
    "The first ProTube release.",
    [
      "Rust, Tokio, Axum and React application architecture.",
      "Linux/Windows release packaging, LAN pairing and TLS.",
    ],
  ],
] as const;
export default function Info({
  release,
  notFound = false,
}: {
  release?: Release;
  notFound?: boolean;
}) {
  const path = useLocation().pathname;
  const name = path.slice(1);
  const root = useRef<HTMLDivElement>(null);
  usePageMotion(root, name);
  const articleSections: Record<string, string[]> = {
    security: [
      "Linux subprocess isolation",
      "Windows process controls",
      "Validated destinations and file placement",
      "Storage management",
      "LAN authentication",
      "Release verification",
      "Report a concern privately",
    ],
    privacy: [
      "This website",
      "Website views",
      "GitHub and external requests",
      "Video preview delivery",
      "Optional project support",
      "Browser storage",
      "The local application",
      "Retention and contact",
    ],
    terms: [
      "Use of ProTube",
      "Permissions and platform rules",
      "Third-party services",
      "License and distribution",
      "Availability and support",
    ],
  };
  const ArtIcon =
    (
      {
        changelog: GitBranch,
        privacy: LockKeyhole,
        terms: FileText,
        contact: MessageCircle,
      } as Record<string, typeof ShieldCheck>
    )[name] || ShieldCheck;
  const titles: Record<string, string> = {
    changelog: "Every release, in the open.",
    security: "Understand the boundaries.",
    privacy: "Privacy, with clear boundaries.",
    terms: "Responsible use starts here.",
    contact: "A direct line to the developer.",
  };
  if (notFound)
    return (
      <div className="container error-page">
        <Meta
          title="Page not found"
          description="Find ProTube downloads and documentation."
          noindex
        />
        <h1 tabIndex={-1}>This path ends here.</h1>
        <div className="error-coordinate" aria-hidden="true">
          404<span>Route not found</span>
        </div>
        <p>Your next download doesn’t have to.</p>
        <RouteVisual kind="chuunibyou" />
        <Link className="button primary" to="/">
          Back to ProTube <ArrowRight size={17} />
        </Link>
      </div>
    );
  return (
    <div className={"container info-page info-" + name} ref={root}>
      <Meta
        title={name[0].toUpperCase() + name.slice(1)}
        description={titles[name]}
      />
      <div className="info-hero">
        <div className="page-intro" data-page-title>
          <h1 tabIndex={-1}>{titles[name]}</h1>
          <p>
            {
              (
                {
                  changelog:
                    "The changes, the context and the release files. Follow ProTube as it evolves.",
                  security:
                    "A look inside the boundaries between a media link, external tools and your machine.",
                  privacy:
                    "Understand what stays on your computer, what your browser requests and who handles it.",
                  terms:
                    "Clear expectations for using a locally operated media tool responsibly.",
                  contact:
                    "Built in the open. Improved together. Reach the person behind ProTube.",
                } as Record<string, string>
              )[name]
            }
          </p>
        </div>
        <div className={"info-art info-art-" + name} data-page-art>
          {name === "security" ? (
            <MotionIllustration
              kind="security"
              platform="Host-specific isolation"
            />
          ) : (
            <>
              <ArtIcon size={68} strokeWidth={1.2} />
              <div>
                <strong>
                  {
                    (
                      {
                        changelog: "Every change has a history.",
                        privacy: "Your machine is the starting point.",
                        terms: "Your media. Your responsibility.",
                        contact: "Hello, I’m Chandan.",
                      } as Record<string, string>
                    )[name]
                  }
                </strong>
                <span>
                  {
                    (
                      {
                        changelog: "Release notes · verified GitHub assets",
                        privacy: "Website and local app explained separately",
                        terms: "Permissions · platform rules · licensing",
                        contact: "Developer of ProTube · @coder_chandan",
                      } as Record<string, string>
                    )[name]
                  }
                </span>
              </div>
            </>
          )}
        </div>
      </div>
      <RouteVisual
        kind={
          (
            {
              changelog: "fate",
              security: "cid",
              privacy: "lonely",
              terms: "nino",
              contact: "chika",
            } as Record<string, RouteVisualKind>
          )[name] ?? "bocchi"
        }
        wide
      />
      {articleSections[name] && (
        <nav className="article-index" aria-label="Article sections">
          <strong>In this guide</strong>
          {articleSections[name].map((title) => (
            <a
              key={title}
              href={"#" + title.toLowerCase().replace(/[^a-z0-9]+/g, "-")}
            >
              {title}
              <ArrowRight size={13} />
            </a>
          ))}
          <Link to="/contact">
            Need a hand? <Send size={14} />
          </Link>
        </nav>
      )}
      {name === "changelog" && (
        <>
          <p className="article-intro">
            Version history from the repository changelog. Release files are
            published on GitHub.
          </p>
          <div className="release-history">
            <nav className="release-index" aria-label="Release versions">
              <strong>Release archive</strong>
              {changes.map(([version]) => (
                <a key={version} href={"#release-" + version}>
                  v{version}
                  <ArrowRight size={14} />
                </a>
              ))}
            </nav>
            <div className="release-timeline">
              {changes.map(([version, title, entries]) => (
                <section
                  className="changelog-entry"
                  key={version}
                  id={"release-" + version}
                >
                  <div>
                    <span className="version-tag">v{version}</span>
                    <p>
                      {version.startsWith("0.1.10")
                        ? "January 1, 2027"
                        : version.startsWith("0.1.9")
                        ? "December 30, 2026"
                        : version.startsWith("0.1.8")
                        ? "December 23, 2026"
                        : version.startsWith("0.1.7")
                          ? "December 13, 2026"
                          : version === "0.1.0"
                            ? "December 9, 2026"
                            : ["0.1.1", "0.1.2"].includes(version)
                              ? "December 10, 2026"
                              : version === "0.1.6"
                                ? "December 12, 2026"
                                : "December 11, 2026"}
                    </p>
                    {version === "0.1.10" && (
                      <span className="tiny-label">CURRENT GUIDE BASELINE</span>
                    )}
                  </div>
                  <div>
                    <h2>{title}</h2>
                    <ul>
                      {entries.map((t) => (
                        <li key={t}>{t}</li>
                      ))}
                    </ul>
                    <External
                      href={REPO + "/releases/tag/v" + version}
                      className="text-link"
                    >
                      Release on GitHub ↗
                    </External>
                  </div>
                </section>
              ))}
            </div>
          </div>
          {release && (
            <External href={release.html_url} className="button secondary">
              View published {release.version} assets <Github size={17} />
            </External>
          )}
        </>
      )}
      {name === "security" && (
        <div className="prose security-prose">
          <p className="article-intro">
            ProTube combines host-level controls, validated requests, private
            staging, and explicit resource checks. The effective protections
            depend on the operating system and available capabilities.
          </p>
          <div className="notice">
            <ShieldCheck size={22} />
            <p>
              Linux StrictOs and Windows ProxyCompatibility provide different
              boundaries. Diagnostics report the available tier. Review these
              limits before trusting a host or enabling LAN access.
            </p>
          </div>
          <section id="linux-subprocess-isolation">
            <h2>Linux subprocess isolation</h2>
            <p>
              On supported Linux hosts, StrictOs uses unprivileged user and
              network namespaces, Landlock filesystem restrictions, and an
              AF_UNIX SSRF bridge for yt-dlp. Local FFmpeg processing runs in an
              airgapped namespace. Availability depends on host kernel
              capabilities and policy.
            </p>
          </section>
          <section id="windows-process-controls">
            <h2>Windows process controls</h2>
            <p>
              Windows Job Objects manage process trees, cancellation and
              teardown. The SSRF proxy constrains supported proxied traffic.
              ProxyCompatibility does not provide the same OS-enforced network
              boundary as Linux namespaces. External programs that bypass proxy
              configuration remain a limitation.
            </p>
          </section>
          <section id="validated-destinations-and-file-placement">
            <h2>Validated destinations and file placement</h2>
            <p>
              URL guards reject restricted protocols, private destinations,
              embedded credentials and unsupported media URLs. Direct HTTP
              redirects are validated, and outbound proxied requests use SSRF
              checks.
            </p>
            <p>
              Private per-job staging and symlink/reparse-point validation guard
              output boundaries. Final files use collision-safe publication.
              External subprocesses still open string paths; Rust validation
              does not eliminate every filesystem race in an external
              executable.
            </p>
          </section>
          <section id="storage-management">
            <h2>Storage management</h2>
            <p>
              SQLite leases and reservations coordinate independent instances.
              Active-job monitoring checks materialized storage and host free
              space. These are soft quotas. Fast subprocess writes can exceed a
              threshold between observation and termination.
            </p>
          </section>
          <section id="lan-authentication">
            <h2>LAN authentication</h2>
            <p>
              LAN mode defaults to HTTPS, short-lived one-time pairing codes,
              secure session cookies, CSRF checks and brute-force limits. Verify
              the host’s printed certificate fingerprint. Remote clients cannot
              invoke dependency installation.
            </p>
          </section>
          <section id="release-verification">
            <h2>Release verification</h2>
            <p>
              Installers and the updater compare binary SHA-256, manifest size
              and identity, version, and embedded commit metadata. A previous
              executable is preserved until verification succeeds. Integrity
              metadata is served from the same GitHub release and is not an
              independent publisher signature.
            </p>
          </section>
          <section id="report-a-concern-privately">
            <h2>Report a concern privately</h2>
            <p>
              Contact the maintainer before posting sensitive reproduction
              details. Share sanitized diagnostics and avoid credentials,
              session cookies or private URLs.
            </p>
            <External className="button secondary" href={TELEGRAM}>
              <Send size={17} />
              Contact the Developer
            </External>
          </section>
        </div>
      )}
      {name === "privacy" && (
        <div className="prose">
          <div className="notice">
            <strong>
              Policy draft · owner approval required before public deployment
            </strong>
            <p>
              The final hosting provider, deployment domain, operator details
              and applicable retention practices must be confirmed by the owner.
            </p>
          </div>
          <section id="this-website">
            <h2>This website</h2>
            <p>
              This is a product and documentation website with no account system
              or advertising. Production hosting can use Vercel Web Analytics to
              measure page views. A read-only server endpoint publishes the
              aggregate total; it does not accept media URLs or perform
              third-party media downloads.
            </p>
            <p>
              Your hosting provider may process IP addresses, request
              timestamps, user-agent information, access logs and operational
              security data. Its collection and retention policies depend on the
              chosen provider and deployment configuration.
            </p>
          </section>
          <section id="website-views">
            <h2>Website views</h2>
            <p>
              When enabled in production, Vercel Web Analytics records page
              views, including client-side navigation. The public badge shows
              total recorded views since analytics was enabled, not unique
              people or application downloads. Refreshing or revisiting a page
              can count again. Ad blockers and privacy controls can cause
              undercounting.
            </p>
            <p>
              Vercel uses request-derived identifiers without analytics cookies
              and discards visitor identification after 24 hours. This does not
              reset the aggregate view total. This website does not build a
              raw-IP database or use browser fingerprinting APIs. Local and
              preview builds do not inject the analytics script, and the
              integration respects Do Not Track and Global Privacy Control. URLs
              sent by the integration have query strings and fragments removed;
              unknown routes and custom events are dropped.
            </p>
            <p>
              The public counter exposes only an aggregate number and update
              status. Its server-side access token is never sent to visitors.
              Totals are cached briefly and remain associated with the Vercel
              project across redeployments. Deleting project data, changing
              projects, disabling collection or provider changes can affect
              availability. Counts do not include unrecorded visits before
              analytics was enabled.
            </p>
            <p>
              See{" "}
              <a
                href="https://vercel.com/docs/analytics/privacy-policy"
                target="_blank"
                rel="noopener noreferrer"
              >
                Vercel Web Analytics privacy documentation
              </a>{" "}
              for provider collection and retention details.
            </p>
          </section>
          <section id="github-and-external-requests">
            <h2>GitHub and external requests</h2>
            <p>
              The browser makes a bounded request to GitHub’s public release
              API. Downloads and integrity files are linked directly to GitHub.
              GitHub receives the usual connection and request information.
              External links, including Telegram, are governed by their
              respective services.
            </p>
          </section>
          <section id="video-preview-delivery">
            <h2>Video preview delivery</h2>
            <p>
              The homepage showcase streams from Mux when it enters view. Mux
              and its delivery providers receive connection information such as
              your IP address and media requests. A small buffer loads as you
              scroll toward the preview. Playback is muted, and adaptive segment
              loading stops after it leaves view or the tab is hidden. Native
              HLS buffering is managed by the browser. Reduced-motion and
              data-saving preferences keep a local poster instead. No Mux
              analytics SDK is included. Provider access logs follow{" "}
              <a
                href="https://www.mux.com/privacy"
                target="_blank"
                rel="noopener noreferrer"
              >
                Mux’s privacy policy
              </a>
              .
            </p>
          </section>
          <section id="optional-project-support">
            <h2>Optional project support</h2>
            <p>
              The contact page displays a self-hosted UPI QR code and public
              payment addresses. Copying an address does not initiate a payment
              or contact a payment provider. Donations happen in the payment or
              wallet app you choose, under that provider’s privacy practices.
              This website has no payment backend or wallet connection.
            </p>
          </section>
          <section id="browser-storage">
            <h2>Browser storage</h2>
            <p>
              The theme follows a 7 AM–4 PM light schedule and is dark the rest
              of the day using GMT+5:30; a manual toggle lasts until the next
              scheduled switch. The schedule is calculated locally and is not
              saved. Local storage holds public release metadata with a one-hour
              cache lifetime. No user identifier is created. Browser-provided
              operating-system information is used locally to suggest a download
              platform. This local platform suggestion is not sent as a custom
              analytics event. Vercel may independently derive browser and
              device information from analytics requests.
            </p>
            <p>
              Clear this site’s browser storage to remove cached release
              metadata. Denying local storage does not prevent use of the
              website.
            </p>
          </section>
          <section id="the-local-application">
            <h2>The local application</h2>
            <p>
              The locally installed ProTube application stores settings,
              download history, update state and storage-coordination data on
              the host. yt-dlp and other media requests contact the platforms
              and services necessary for extraction and delivery. Optional
              cookie use can expose authenticated access to the relevant local
              downloader process.
            </p>
            <p>
              LAN clients connect to the host you start. The host manages
              pairing and session state. Uninstall preserves application data
              and downloaded media by default; inspect the configured host
              directories before choosing separate manual deletion.
            </p>
          </section>
          <section id="retention-and-contact">
            <h2>Retention and contact</h2>
            <p>
              Theme preferences remain until changed or cleared. Release cache
              entries are reused for up to an hour. Hosting access-log retention
              requires owner/provider confirmation. Local application retention
              follows its host configuration.
            </p>
            <External className="text-link" href={TELEGRAM}>
              Contact the Developer ↗
            </External>
          </section>
        </div>
      )}
      {name === "terms" && (
        <div className="prose">
          <div className="notice">
            <strong>
              Terms draft · owner approval required before public deployment
            </strong>
            <p>
              Operator details, jurisdiction and a project-wide license notice
              require confirmation.
            </p>
          </div>
          <section id="use-of-protube">
            <h2>Use of ProTube</h2>
            <p>
              ProTube is a locally operated media downloading tool. You control
              the host, URLs, output selections and permissions. This website
              provides installation information and links to releases.
            </p>
          </section>
          <section id="permissions-and-platform-rules">
            <h2>Permissions and platform rules</h2>
            <p>
              You are responsible for obtaining permission to download and use
              content, complying with applicable copyright law, and respecting
              platform terms. Do not use ProTube to access content you are not
              authorized to obtain.
            </p>
          </section>
          <section id="third-party-services">
            <h2>Third-party services</h2>
            <p>
              ProTube is not affiliated with YouTube, Instagram, X, Reddit or their
              owners. Names and trademarks identify supported services. Platform
              changes can affect extraction, availability, formats and
              compatibility.
            </p>
          </section>
          <section id="license-and-distribution">
            <h2>License and distribution</h2>
            <p>
              ProTube is licensed under the MIT License (see{" "}
              <code>LICENSE</code> in the repository root). Third-party
              external tools and dependencies retain their respective licenses.
            </p>
          </section>
          <section id="availability-and-support">
            <h2>Availability and support</h2>
            <p>
              Review release notes, platform limitations and integrity files
              before installation. Support is provided through the project’s
              issue tracker and developer contact. These draft terms do not
              introduce a paid service or a compatibility guarantee.
            </p>
            <Link className="text-link" to="/contact">
              Contact and support <ArrowRight size={16} />
            </Link>
          </section>
        </div>
      )}
      {name === "contact" && (
        <>
          <p className="article-intro">
            A question, a rough edge, or an idea for ProTube? Reach the
            maintainer or open a useful issue.
          </p>
          <div className="contact-grid">
            <External className="contact-card" href={TELEGRAM}>
              <Send size={28} />
              <h2>Contact the Developer</h2>
              <p>Telegram · @coder_chandan</p>
              <span className="text-link">
                Open Telegram <ArrowRight size={17} />
              </span>
            </External>
            <External className="contact-card" href={REPO + "/issues"}>
              <Bug size={28} />
              <h2>Report an issue</h2>
              <p>Track a bug or propose an improvement.</p>
              <span className="text-link">
                GitHub issues <ArrowRight size={17} />
              </span>
            </External>
          </div>
          <SupportProject />
          <div className="prose">
            <h2>A good report starts with context.</h2>
            <p>
              Include your ProTube version, operating system, build information,
              dependency diagnostics, reproduction steps and relevant sanitized
              error messages.
            </p>
            <Command
              code={"protube --version\nprotube --build-info\nprotube --doctor"}
            />
            <p>
              Remove passwords, authentication cookies, tokens, pairing codes,
              private URLs and personal paths before sharing output publicly.
            </p>
            <div className="inline-links">
              <External href={REPO}>Repository ↗</External>
              <External href={REPO + "/releases"}>All releases ↗</External>
              <Link to="/docs/troubleshooting">Troubleshooting →</Link>
            </div>
          </div>
        </>
      )}
    </div>
  );
}

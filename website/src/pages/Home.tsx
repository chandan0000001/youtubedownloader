import { useRef } from "react";
import { useProductMotion } from "../hooks/useProductMotion";
import { ShowcaseVideo } from "../components/ShowcaseVideo";
import { PrivacyFlow } from "../components/PrivacyFlow";
import { EngineDemo } from "../components/EngineDemo";
import { Link } from "react-router-dom";
import {
  ArrowDown,
  ArrowRight,
  ArrowUpRight,
  Check,
  Download,
  Github,
  HardDrive,
  Layers3,
  Monitor,
  PackageCheck,
  ShieldCheck,
  TerminalSquare,
} from "lucide-react";
import { TotalViews } from "../components/TotalViews";
import { Terminal } from "../components/Terminal";
import { Command } from "../components/Command";
import { Meta } from "../components/Meta";
import { External } from "../App";
import { REPO } from "../config";
import type { Release } from "../release";
export default function Home({ release }: { release: Release }) {
  const motionRoot = useRef<HTMLDivElement>(null);
  useProductMotion(motionRoot);
  return (
    <div ref={motionRoot} className="product-home">
      <Meta
        title="Your media. Your machine. Your control."
        description="Discover ProTube, a Rust-powered media downloader with terminal and browser interfaces, intelligent storage management, and straightforward setup."
      />
      <section className="home-introduction container">
        <div className="home-intro-heading">
          <h1 tabIndex={-1}>
            Built with Rust.
            <br />
            <span>Yours to control.</span>
          </h1>
          <div className="home-meta">
            <Link to="/changelog" className="home-release">
              <span className="status-dot" /> {release.version}{" "}
              <ArrowUpRight size={14} />
            </Link>
            <TotalViews />
          </div>
        </div>
        <div className="home-intro-action">
          <p>Your privacy matters.</p>
          <p>
            A little software that lives in your terminal. Bring video, audio
            and playlists home—or open your local browser studio. Your files,
            your settings, your machine.
          </p>
          <div className="hero-actions">
            <Link className="button primary" to="/download">
              <Download size={18} /> Get ProTube <ArrowRight size={17} />
            </Link>
            <External href={REPO} className="home-source-link">
              <Github size={17} /> Explore the source <ArrowUpRight size={14} />
            </External>
          </div>
          <p className="home-platforms">
            Linux &amp; Windows x86_64 <span>·</span>{" "}
            <Link to="/download/macos">macOS source builds</Link>
          </p>
        </div>
        <div
          className="local-workspace"
          role="region"
          aria-label="ProTube terminal and browser previews"
        >
          <div className="workspace-toolbar">
            <span className="workspace-brand">
              <Layers3 size={18} /> One engine. Your choice of interface.
            </span>
            <span className="workspace-location">
              <span className="status-dot" /> Runs on your computer
            </span>
          </div>
          <div className="workspace-surfaces">
            <div className="workspace-terminal">
              <div className="workspace-interface-label">
                <TerminalSquare size={16} />
                <span>For the command line</span>
                <Link to="/docs/cli" aria-label="Read the terminal guide">
                  <ArrowUpRight size={17} />
                </Link>
              </div>
              <Terminal />
            </div>
            <div className="workspace-browser">
              <div className="workspace-interface-label">
                <Monitor size={16} />
                <span>For the bigger picture</span>
                <Link to="/docs/browser" aria-label="Read the browser guide">
                  <ArrowUpRight size={17} />
                </Link>
              </div>
              <Link
                to="/docs/browser"
                className="workspace-screen"
                aria-label="Explore the browser studio"
              >
                <img
                  src="/images/studio.webp"
                  srcSet="/images/studio-768.webp 768w, /images/studio.webp 1191w"
                  sizes="(max-width: 780px) 90vw, 720px"
                  width="1191"
                  height="850"
                  alt="Actual ProTube browser studio with media input and download controls"
                  fetchPriority="high"
                />
              </Link>
              <div className="workspace-browser-launch">
                <code>protube --port auto</code>
                <span>
                  Open your local studio <ArrowUpRight size={14} />
                </span>
              </div>
            </div>
          </div>
          <div className="workspace-footer">
            <span>
              <HardDrive size={15} /> Your media stays on your disk.
            </span>
            <Link to="/security">
              Explore the security architecture <ArrowRight size={15} />
            </Link>
          </div>
        </div>
      </section>
      <div className="source-strip">
        <div className="container">
          <span>ONE STUDIO. YOUR SOURCES.</span>
          <strong>YouTube</strong>
          <strong>YouTube Music</strong>
          <strong>Instagram</strong>
          <strong>X / Twitter</strong>
          <Link to="/docs/cli">
            Explore supported links <ArrowRight size={15} />
          </Link>
        </div>
      </div>
      <section
        className="container section privacy-section"
        aria-labelledby="privacy-heading"
      >
        <div className="section-heading">
          <h2 id="privacy-heading">
            Keep the download.
            <br />
            Keep control.
          </h2>
          <p>
            Some download sites process your link on their servers. ProTube runs
            on your computer. Here’s what changes.
          </p>
        </div>
        <PrivacyFlow />
      </section>
      <section className="container section workflow-section" id="how-it-works">
        <div className="section-heading">
          <div>
            <h2>
              One link in.
              <br />
              Every detail handled.
            </h2>
          </div>
          <p>
            Download a single clip or work through a playlist. ProTube handles
            inspection, processing, and final file placement on your machine.
          </p>
        </div>
        <EngineDemo />
      </section>
      <section className="container section interface-section">
        <div className="interface-copy">
          <h2>
            The command line.
            <br />
            And the bigger picture.
          </h2>
          <p>
            Stay in the terminal or open the browser studio for format
            selection, playlists, queue management, and history.
          </p>
          <ul className="check-list">
            <li>
              <Check />A browser interface served by your own computer
            </li>
            <li>
              <Check />
              Shared settings and history across app instances
            </li>
            <li>
              <Check />
              Phone access over your LAN, with pairing
            </li>
          </ul>
          <Link className="text-link" to="/docs/browser">
            Meet the browser interface <ArrowRight size={16} />
          </Link>
        </div>
        <div className="studio-stage">
          <div className="studio-stage-note">
            <span className="status-dot" /> Served by your computer. Open in
            your browser.
          </div>
          <div className="product-frame">
            <div className="frame-toolbar">
              <span className="status-dot" />
              127.0.0.1:5050{" "}
              <span>Local browser studio · custom --port &amp; auto</span>
            </div>
            <img
              src="/images/studio.webp"
              width="1191"
              height="850"
              srcSet="/images/studio-768.webp 768w, /images/studio.webp 1191w"
              sizes="(max-width: 560px) calc(100vw - 80px), (max-width: 780px) calc(100vw - 104px), 680px"
              loading="lazy"
              alt="ProTube local browser studio with media link input and host or browser delivery controls"
            />
          </div>
          <div className="studio-stage-footer">
            <span>Formats. Playlists. Queue. History.</span>
            <Link to="/docs/lan">
              On your phone, too <ArrowUpRight size={15} />
            </Link>
          </div>
        </div>
      </section>
      <section className="lifecycle-section">
        <div className="container lifecycle-layout">
          <div className="lifecycle-copy">
            <PackageCheck size={34} />
            <h2>
              A proper app.
              <br />
              From hello to goodbye.
            </h2>
            <p>
              Install for your user. Check your tools. Update with verification.
              Remove the application while keeping your media and shared
              dependencies.
            </p>
            <Link className="text-link" to="/docs/lifecycle">
              Explore the application lifecycle <ArrowRight size={17} />
            </Link>
          </div>
          <div className="lifecycle-ledger">
            {[
              [
                "Install",
                "protube --install",
                "Per-user installation. Windows Installed Apps registration.",
              ],
              [
                "Check",
                "protube --doctor",
                "Inspect dependencies without a network request.",
              ],
              [
                "Update",
                "protube update",
                "Verified replacement, with an explicit restart step.",
              ],
              [
                "Remove",
                "protube --uninstall",
                "Confirmed removal. Keep media, settings and shared tools.",
              ],
            ].map(([name, command, text]) => (
              <div className="lifecycle-row" key={name}>
                <span>{name}</span>
                <div>
                  <code>{command}</code>
                  <p>{text}</p>
                </div>
                <ArrowUpRight size={17} />
              </div>
            ))}
          </div>
        </div>
      </section>
      <ShowcaseVideo />
      <section className="container section engineered">
        <div className="section-heading">
          <div>
            <h2>
              The details make
              <br />
              the difference.
            </h2>
          </div>
          <Link className="text-link" to="/security">
            Understand the boundaries <ArrowRight size={16} />
          </Link>
        </div>
        <div className="feature-grid">
          {[
            [
              HardDrive,
              "Storage before starting",
              "Media estimates, peak processing space, and cross-process reservations help protect the host disk.",
            ],
            [
              Layers3,
              "A queue that keeps moving",
              "Concurrent jobs, playlist selection, and a bounded queue let you manage several downloads.",
            ],
            [
              ShieldCheck,
              "Documented protections",
              "Private staging, guarded file placement, LAN authentication, and platform-specific subprocess isolation.",
            ],
            [
              TerminalSquare,
              "Setup without the guesswork",
              "The installation assistant checks real executable availability, plans missing dependencies, and rechecks setup.",
            ],
          ].map(([Icon, title, body]) => {
            const FeatureIcon = Icon as typeof HardDrive;
            return (
              <article key={String(title)}>
                <FeatureIcon size={24} />
                <h3>{String(title)}</h3>
                <p>{String(body)}</p>
              </article>
            );
          })}
        </div>
      </section>
      <section className="container faq-section">
        <div>
          <h2>
            A few useful
            <br />
            answers.
          </h2>
          <p>The practical details, before your first download.</p>
          <Link to="/docs" className="text-link">
            Open the complete handbook <ArrowRight size={16} />
          </Link>
        </div>
        <div className="faq-list">
          {[
            [
              "Does this website download media?",
              "No. Install ProTube on your own computer. The terminal and browser studio use your local ProTube host, its network connection, and its configured storage.",
            ],
            [
              "Which sources and formats are supported?",
              "YouTube videos, Shorts, YouTube Music and playlists; Instagram posts, /share/ links, reels and carousels; and X/Twitter status media. Choose available MP4 video quality or MP3, M4A and WAV audio. Source access and available formats can change.",
            ],
            [
              "Do I need Rust or Node.js?",
              "Not for official Linux or Windows precompiled binaries. yt-dlp, FFmpeg/FFprobe, full YouTube Deno/EJS requirements, and optional Instagram gallery-dl fallback are checked by the setup assistant. Rust and Node.js belong to the separate developer source-build workflow.",
            ],
            [
              "Can I use ProTube from my phone?",
              "Yes, through the browser on your LAN while your computer runs the host. Start LAN mode, verify its HTTPS certificate fingerprint and pair with the short-lived host code. The phone does not run the Rust binary.",
            ],
            [
              "Where do my downloaded files go?",
              "Host-save mode uses the configured download directory, by default Downloads/ProDownloader with platform folders. Browser delivery is temporary and can expire. Choose host-save mode for a persistent library.",
            ],
            [
              "What happens when I update or uninstall?",
              "Update discovery runs in the background; verified replacement is a separate action. The uninstaller removes the app while preserving downloaded media, configuration, history, cookies and shared dependencies.",
            ],
          ].map(([question, answer]) => (
            <details key={question}>
              <summary>{question}</summary>
              <p>{answer}</p>
            </details>
          ))}
        </div>
      </section>
      <section className="container bottom-cta">
        <div>
          <h2>
            Make some space
            <br />
            for ProTube.
          </h2>
          <Link className="button primary" to="/download">
            Choose your platform <ArrowDown size={17} />
          </Link>
        </div>
        <div className="cta-command">
          <Command
            code={
              "protube --port 5050\n# Or choose any open port\nprotube --5173   # or --port auto"
            }
            expected="A local URL (clickable in supported terminals) opens the browser studio."
          />
          <p>
            The official website helps you install the app.
            <br />
            Media downloads run on your own host.
          </p>
        </div>
      </section>
    </div>
  );
}

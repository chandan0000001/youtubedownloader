import { useRef } from "react";
import { useProductMotion } from "../hooks/useProductMotion";
import { ShowcaseVideo } from "../components/ShowcaseVideo";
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
  ShieldCheck,
  TerminalSquare,
} from "lucide-react";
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
    <div ref={motionRoot}>
      <Meta
        title="Your media. Your machine. Your control."
        description="Discover ProTube, a Rust-powered media downloader with terminal and browser interfaces, intelligent storage management, and straightforward setup."
      />
      <section className="hero container">
        <div className="hero-copy">
          <Link to="/changelog" className="release-pill">
            <span className="status-dot" />
            {release.version} is available <ArrowRight size={13} />
          </Link>
          <h1 tabIndex={-1}>
            Your media.
            <br />
            Your machine.
            <br />
            <span className="rgb-text">Your control.</span>
          </h1>
          <p className="hero-tagline">
            Lives in your terminal. Comes alive for your media.
          </p>
          <p className="hero-description">
            A media download studio built with Rust. Choose the terminal or your
            browser, find your format, and keep your files right where you want
            them.
          </p>
          <div className="hero-actions">
            <Link className="button primary" to="/download">
              <Download size={18} />
              Download ProTube <ArrowRight size={17} />
            </Link>
            <External href={REPO} className="button secondary">
              <Github size={18} />
              View on GitHub
            </External>
          </div>
          <p className="platform-note">
            <Monitor size={14} />
            Linux & Windows x86_64 <span>·</span>
            <Link to="/download/macos">
              macOS source builds <ArrowUpRight size={12} />
            </Link>
          </p>
        </div>
        <div className="hero-terminal">
          <div className="terminal-caption">
            <span className="tiny-label">
              THE TERMINAL, WITH A LITTLE PERSONALITY
            </span>
            <span className="caption-line" />
          </div>
          <Terminal />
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
      <ShowcaseVideo />
      <section className="container section workflow-section">
        <div className="section-heading">
          <div>
            <h2>
              A simple flow.
              <br />
              Room for the details.
            </h2>
          </div>
          <p>
            Download a single clip or work through a playlist. ProTube handles
            inspection, processing, and final file placement on your machine.
          </p>
        </div>
        <div className="workflow-grid">
          {[
            [
              "Paste your link",
              "Start with a supported video, playlist, post, or reel. Metadata and available storage are prepared in parallel.",
            ],
            [
              "Make it yours",
              "Select MP4 video, MP3, M4A, or WAV audio. Choose available quality and the playlist items you want.",
            ],
            [
              "Keep an eye on it",
              "Follow bytes, speed, and processing stages. Save on the host or transfer a result through your connected browser.",
            ],
          ].map(([title, body], i) => (
            <article key={title}>
              <span className="step-number">0{i + 1}</span>
              <h3>{title}</h3>
              <p>{body}</p>
            </article>
          ))}
        </div>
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
      </section>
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

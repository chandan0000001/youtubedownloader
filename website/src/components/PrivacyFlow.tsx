import { useEffect, useRef, useState } from "react";
import {
  ArrowRight,
  ArrowUpRight,
  Check,
  Database,
  ExternalLink,
  Globe,
  HardDrive,
  Link2,
  Monitor,
  Server,
  ShieldCheck,
  TerminalSquare,
  TriangleAlert,
} from "lucide-react";
import { PrivacyReaction } from "./PrivacyReaction";
import { PrivacyThreatScene } from "./PrivacyThreatScene";
import { Link } from "react-router-dom";

const explanations = [
  "A download website receives your link. ProTube requests media from your own computer.",
  "With ProTube, downloads run on your host using local tools. Linux and Windows provide different security controls.",
  "History and settings stay on your host. Media platforms still receive requests; release checks contact GitHub.",
];

export function PrivacyFlow() {
  const root = useRef<HTMLDivElement>(null);
  const [stage, setStage] = useState(0);
  useEffect(() => {
    const element = root.current;
    if (!element) return;
    let disposed = false;
    let cleanup: (() => void) | undefined;
    void import("gsap")
      .then(({ gsap }) => {
        if (disposed) return;
        const media = gsap.matchMedia();
        media.add(
          {
            motion: "(prefers-reduced-motion: no-preference)",
            reduced: "(prefers-reduced-motion: reduce)",
          },
          (context) => {
            if (context.conditions?.reduced) {
              setStage(2);
              return;
            }
            let visible = false;
            const timeline = gsap.timeline({
              paused: true,
              repeat: -1,
              repeatDelay: 0.35,
            });
            for (let step = 0; step < 3; step++) {
              timeline.call(() => setStage(step), [], step * 0.9);
              timeline.fromTo(
                element.querySelectorAll(
                  `[data-privacy-step="${step}"] .privacy-node-icon`,
                ),
                { scale: 0.94 },
                { scale: 1, duration: 0.4, ease: "power3.out" },
                step * 0.9,
              );
            }
            timeline.fromTo(
              element.querySelectorAll(".privacy-route-fill"),
              { scaleX: 0 },
              { scaleX: 1, duration: 1.8, ease: "none" },
              0,
            );
            const riskDevice = element.querySelector(
              '.remote-lane [data-privacy-step="2"] .privacy-node-icon',
            );
            timeline.to(
              riskDevice,
              {
                keyframes: [
                  { x: -3, rotation: -3 },
                  { x: 3, rotation: 3 },
                  { x: -2, rotation: -2 },
                  { x: 2, rotation: 2 },
                  { x: 0, rotation: 0 },
                ],
                duration: 0.55,
                ease: "none",
              },
              1.9,
            );
            timeline.fromTo(
              element.querySelectorAll(".privacy-glitch"),
              { opacity: 0, x: -8 },
              { opacity: 0.8, x: 5, duration: 0.18, stagger: 0.08 },
              1.9,
            );
            timeline.to(
              element.querySelectorAll(".privacy-glitch"),
              { opacity: 0, x: 10, duration: 0.22 },
              2.25,
            );
            timeline.fromTo(
              element.querySelectorAll(".privacy-confirm-ring"),
              { scale: 0.8, opacity: 0.8 },
              {
                scale: 1.5,
                opacity: 0,
                duration: 0.8,
                stagger: 0.16,
                ease: "power2.out",
              },
              1.8,
            );
            timeline.fromTo(
              element.querySelectorAll(".privacy-reaction-media"),
              { scale: 0.97 },
              { scale: 1, duration: 0.45, ease: "power3.out" },
              1.8,
            );
            timeline.to({}, { duration: 0.65 });
            const sync = () =>
              visible && !document.hidden
                ? timeline.resume()
                : timeline.pause();
            const observer = new IntersectionObserver(
              ([entry]) => {
                visible = entry.isIntersecting;
                sync();
              },
              { threshold: 0.25 },
            );
            observer.observe(element);
            document.addEventListener("visibilitychange", sync);
            return () => {
              observer.disconnect();
              document.removeEventListener("visibilitychange", sync);
              timeline.revert();
            };
          },
          element,
        );
        cleanup = () => media.revert();
      })
      .catch(() => {
        /* Both complete paths remain readable without animation. */
      });
    return () => {
      disposed = true;
      cleanup?.();
    };
  }, []);

  return (
    <div
      className="privacy-flow"
      ref={root}
      role="region"
      aria-label="Illustrative download privacy comparison"
      data-stage={stage}
    >
      <div className="privacy-lane remote-lane">
        <div className="privacy-lane-heading">
          <span>
            <Globe size={20} /> Using a download website
          </span>
          <span>Your link goes to another service</span>
        </div>
        <div className="privacy-route">
          <div className="privacy-route-track" aria-hidden="true">
            <span className="privacy-route-fill" />
          </div>
          {[
            { Icon: Link2, title: "Your browser", text: "Submit a media link" },
            {
              Icon: Server,
              title: "Their server",
              text: "They handle the download",
            },
            {
              Icon: Monitor,
              title: "Your device",
              text: "Check what you receive",
            },
          ].map(({ Icon, title, text }, i) => (
            <div
              key={title}
              className="privacy-route-node"
              data-privacy-step={i}
              data-active={stage >= i}
            >
              <span className="privacy-node-icon">
                <Icon size={25} />
                {i === 2 && (
                  <>
                    <span
                      className="privacy-glitch glitch-top"
                      aria-hidden="true"
                    />
                    <span
                      className="privacy-glitch glitch-bottom"
                      aria-hidden="true"
                    />
                  </>
                )}
              </span>
              <strong>{title}</strong>
              <span>{text}</span>
            </div>
          ))}
        </div>
        <PrivacyThreatScene active={stage === 2} />
        <div className="privacy-scenario risk-scenario">
          <TriangleAlert size={16} />
          <span>Watch for fake download buttons and redirects</span>
          <span>Risk example—not a detected attack</span>
        </div>
        <p className="privacy-trust-question">
          <ExternalLink size={15} />
          <span>
            Check who runs the site and what it downloads. Practices vary by
            provider.
          </span>
        </p>
      </div>
      <div className="privacy-lane local-lane">
        <div className="privacy-lane-heading">
          <span>
            <ShieldCheck size={21} /> Run ProTube yourself
          </span>
          <span>The app runs on your computer</span>
        </div>
        <div className="privacy-route">
          <div className="privacy-route-track" aria-hidden="true">
            <span className="privacy-route-fill" />
          </div>
          {[
            {
              Icon: Globe,
              title: "Media platform",
              text: "YouTube · Instagram · X",
            },
            {
              Icon: TerminalSquare,
              title: "Your ProTube host",
              text: "Rust core + local tools",
            },
            {
              Icon: HardDrive,
              title: "Your disk",
              text: "Files where you choose",
            },
          ].map(({ Icon, title, text }, i) => (
            <div
              key={title}
              className="privacy-route-node"
              data-privacy-step={i}
              data-active={stage >= i}
            >
              <span className="privacy-node-icon">
                <Icon size={25} />
                <span className="privacy-confirm-ring" aria-hidden="true" />
              </span>
              <strong>{title}</strong>
              <span>{text}</span>
            </div>
          ))}
        </div>
        <PrivacyReaction kind="control" active={stage === 2} />
        <div className="privacy-scenario control-scenario">
          <ShieldCheck size={17} />
          <span>Your files and history stay on your host.</span>
          <span>No ProTube account needed</span>
        </div>
        <ul className="privacy-local-facts">
          <li>
            <Database size={15} /> Local history & settings
          </li>
          <li>
            <Check size={15} /> No ProTube account required
          </li>
          <li>
            <ShieldCheck size={15} /> Linux & Windows security controls
          </li>
        </ul>
      </div>
      <div className="privacy-explanation" aria-live="off">
        <ArrowRight size={18} />
        <p>{explanations[stage]}</p>
      </div>
      <div className="privacy-boundary">
        <p>
          Rust’s memory safety strengthens the application core. External tools
          have separate boundaries. Linux and Windows protections differ; no
          downloader is risk-free.
        </p>
        <Link to="/security">
          See how protection works <ArrowUpRight size={15} />
        </Link>
      </div>
    </div>
  );
}

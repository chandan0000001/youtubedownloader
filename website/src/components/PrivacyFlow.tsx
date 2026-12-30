import { useEffect, useRef, useState } from "react";
import {
  ArrowRight,
  ArrowUpRight,
  Check,
  Database,
  ExternalLink,
  Globe,
  HardDrive,
  ShieldCheck,
  TerminalSquare,
  TriangleAlert,
} from "lucide-react";
import { PrivacyThreatScene } from "./PrivacyThreatScene";
import { LocalDownloadScene } from "./LocalDownloadScene";
import { Link } from "react-router-dom";

const explanations = [
  "A third-party downloader receives your link and controls the file it returns. This is a possible risk, not a claim about every site.",
  "ProTube runs its download workflow on your computer. Media platforms and external tools still receive their required requests.",
  "ProTube publishes the finished file into your chosen folder. Review unfamiliar files before opening them.",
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
                  `[data-privacy-step="${step}"] .privacy-node-icon, [data-privacy-step="${step}"] .threat-flow-icon`,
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
            timeline.fromTo(
              element.querySelectorAll('[data-packet="outbound"]'),
              { xPercent: 0, opacity: 0 },
              {
                xPercent: 600,
                opacity: 1,
                duration: 0.65,
                ease: "power1.inOut",
              },
              0.15,
            );
            timeline.fromTo(
              element.querySelectorAll(".threat-scene-payload"),
              { opacity: 0, y: 7, scale: 0.97 },
              {
                opacity: 1,
                y: 0,
                scale: 1,
                duration: 0.32,
                ease: "power2.out",
              },
              0.92,
            );
            timeline.fromTo(
              element.querySelectorAll('[data-packet="return"]'),
              { xPercent: 0, opacity: 0 },
              {
                xPercent: 600,
                opacity: 1,
                duration: 0.65,
                ease: "power1.inOut",
              },
              1.15,
            );
            const riskDevice = element.querySelector(
              '.remote-lane [data-privacy-step="2"] .threat-flow-icon',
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
              element.querySelectorAll(".local-terminal-file"),
              { scale: 0.97 },
              { scale: 1, duration: 0.45, ease: "power3.out" },
              1.8,
            );
            timeline.fromTo(
              element.querySelectorAll(".local-terminal-progress > span"),
              { scaleX: 0.25 },
              { scaleX: 1, duration: 0.9, ease: "power2.out" },
              1.8,
            );
            timeline.fromTo(
              element.querySelectorAll(".threat-device-alert"),
              { opacity: 0.55, x: 0 },
              { opacity: 1, x: 0, duration: 0.45, ease: "power2.out" },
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
            <Globe size={20} /> Using a third-party downloader
          </span>
          <span>Your link and download pass through its server</span>
        </div>
        <PrivacyThreatScene stage={stage} />
        <div className="privacy-scenario risk-scenario">
          <TriangleAlert size={16} />
          <span>
            A service could return an altered file or bundle unwanted code.
            Opening untrusted code can put your device at risk.
          </span>
          <span>Possible risk · not a detected attack</span>
        </div>
        <p className="privacy-trust-question">
          <ExternalLink size={15} />
          <span>
            The provider controls its server and the files it sends. Practices
            vary; this illustration does not describe every service.
          </span>
        </p>
      </div>
      <div className="privacy-lane local-lane">
        <div className="privacy-lane-heading">
          <span>
            <ShieldCheck size={21} /> Using ProTube on your machine
          </span>
          <span>Download processing runs on your host</span>
        </div>
        <div className="privacy-route">
          <div className="privacy-route-track" aria-hidden="true">
            <span className="privacy-route-fill" />
          </div>
          {[
            {
              Icon: Globe,
              title: "Media platform",
              text: "YouTube · Instagram · X · Reddit",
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
        <LocalDownloadScene />
        <div className="privacy-scenario control-scenario">
          <ShieldCheck size={17} />
          <span>ProTube saves the completed media on your machine.</span>
          <span>No hosted ProTube downloader in between</span>
        </div>
        <ul className="privacy-local-facts">
          <li>
            <Database size={15} /> Local history & settings
          </li>
          <li>
            <Check size={15} /> No ProTube account required
          </li>
          <li>
            <ShieldCheck size={15} /> Platform-specific protections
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
          and media platforms remain separate trust boundaries; Linux and
          Windows protections differ. No downloader is risk-free.
        </p>
        <Link to="/security">
          See how protection works <ArrowUpRight size={15} />
        </Link>
      </div>
    </div>
  );
}

import { useEffect, useRef, useState } from "react";
import {
  ArrowRight,
  Check,
  FileAudio,
  FileVideo,
  FolderCheck,
  Link2,
  ListVideo,
  ScanLine,
  ShieldCheck,
} from "lucide-react";

const examples = {
  Video: {
    icon: FileVideo,
    input: "youtube.com/watch?v=…",
    output: "Video [1080p].mp4",
    format: "MP4 · available source quality",
  },
  Audio: {
    icon: FileAudio,
    input: "music.youtube.com/watch?v=…",
    output: "Track.mp3",
    format: "MP3 · FFmpeg conversion",
  },
  Playlist: {
    icon: ListVideo,
    input: "youtube.com/playlist?list=…",
    output: "Selected playlist items",
    format: "Selected tracks · concurrent queue",
  },
};
const stages = [
  {
    icon: Link2,
    title: "Inspect the link",
    text: "Metadata and storage preparation run in parallel.",
  },
  {
    icon: ShieldCheck,
    title: "Check the space",
    text: "Estimate processing space and reserve capacity before starting.",
  },
  {
    icon: ScanLine,
    title: "Download & process",
    text: "Track transfer stages, then merge or convert with FFmpeg.",
  },
  {
    icon: FolderCheck,
    title: "Publish the file",
    text: "Verify the result and place it safely in the destination folder.",
  },
];

/** An illustrative sequence, never a live download or fabricated job telemetry. */
export function EngineDemo() {
  const root = useRef<HTMLDivElement>(null);
  const [mode, setMode] = useState<keyof typeof examples>("Video");
  const [stage, setStage] = useState(0);
  useEffect(() => {
    const element = root.current;
    if (!element) return;
    const media = window.matchMedia("(prefers-reduced-motion: reduce)");
    let disposed = false;
    let visible = false;
    let cleanup: (() => void) | undefined;
    void import("gsap")
      .then(({ gsap }) => {
        if (disposed) return;
        const timeline = gsap.timeline({
          paused: true,
          repeat: -1,
          repeatDelay: 0.6,
        });
        for (let i = 0; i < stages.length; i++) {
          timeline.call(() => setStage(i), [], i * 1.2);
          timeline.fromTo(
            element.querySelectorAll(".engine-node")[i],
            { scale: 0.94 },
            { scale: 1, duration: 0.35, ease: "power3.out" },
            i * 1.2,
          );
        }
        timeline.fromTo(
          element.querySelector(".engine-current"),
          { scaleX: 0 },
          { scaleX: 1, duration: 3.6, ease: "none" },
          0,
        );
        timeline.to({}, { duration: 1.2 });
        const sync = () => {
          if (media.matches) {
            timeline.pause(0);
            setStage(3);
          } else if (visible && !document.hidden) timeline.resume();
          else timeline.pause();
        };
        const observer = new IntersectionObserver(
          ([entry]) => {
            visible = entry.isIntersecting;
            sync();
          },
          { threshold: 0.2 },
        );
        observer.observe(element);
        media.addEventListener("change", sync);
        document.addEventListener("visibilitychange", sync);
        sync();
        cleanup = () => {
          timeline.revert();
          observer.disconnect();
          media.removeEventListener("change", sync);
          document.removeEventListener("visibilitychange", sync);
        };
      })
      .catch(() => {
        /* The complete static diagram remains available. */
      });
    return () => {
      disposed = true;
      cleanup?.();
    };
  }, []);
  const example = examples[mode];
  const Icon = example.icon;
  return (
    <div
      className="engine-demo"
      ref={root}
      role="region"
      aria-label="Illustrative download engine workflow"
    >
      <div className="engine-demo-top">
        <span className="engine-demo-label">
          <span className="status-dot" /> Inside your ProTube host
        </span>
        <div
          className="engine-modes"
          role="group"
          aria-label="Workflow example"
        >
          {(Object.keys(examples) as (keyof typeof examples)[]).map((name) => (
            <button
              key={name}
              aria-pressed={mode === name}
              onClick={() => setMode(name)}
            >
              {name}
            </button>
          ))}
        </div>
      </div>
      <div className="engine-input">
        <Link2 size={17} />
        <code>{example.input}</code>
        <span>Supported URL</span>
      </div>
      <div className="engine-track" aria-hidden="true">
        <div className="engine-current" />
      </div>
      <ol className="engine-nodes">
        {stages.map(({ icon: StageIcon, title }, i) => (
          <li
            key={title}
            data-state={i === stage ? "active" : i < stage ? "done" : "waiting"}
          >
            <span className="engine-node">
              {i < stage ? <Check size={23} /> : <StageIcon size={23} />}
            </span>
            <span className="engine-node-title">{title}</span>
          </li>
        ))}
      </ol>
      <div className="engine-detail">
        <span className="engine-detail-count">0{stage + 1} / 04</span>
        <p>{stages[stage].text}</p>
      </div>
      <div className="engine-file">
        <span className="engine-file-icon">
          <Icon size={27} />
        </span>
        <div>
          <strong>{example.output}</strong>
          <span>{example.format}</span>
        </div>
        <ArrowRight size={18} />
        <FolderCheck size={23} />
        <span className="engine-local">Your disk</span>
      </div>
      <p className="engine-demo-note">
        Illustrative workflow. No media is downloaded by this website.
      </p>
    </div>
  );
}

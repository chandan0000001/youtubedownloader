import { useEffect, useRef, useState } from "react";
import { useReducedMotion } from "motion/react";
const flows: Record<
  "download" | "audio" | "setup" | "update",
  readonly (readonly string[])[]
> = {
  download: [
    [
      "$ protube",
      "ProTube v0.1.10  /  Download studio",
      "YouTube · Music · Instagram · X · Reddit",
      "",
      "› Paste a supported media URL  (or --port 5173 / --port auto)",
    ],
    [
      "$ protube",
      "✓ Media URL detected",
      "✓ Metadata inspected",
      "✓ Storage prepared in parallel",
      "",
      "Me at the zoo · YouTube · 00:19",
    ],
    [
      "› Choose download type   Video (MP4)",
      "› Resolution             720p",
      "",
      "STORAGE PREFLIGHT",
      "Est. media     1.2 MB",
      "Est. peak      Conservative processing reservation",
      "Available      Checked against host free-disk reserve",
    ],
    [
      "[ (/)═══(/) ]   Downloading video track",
      "━━━━━━━━━━━━╸────   73%",
      "Downloaded 250 KB · bytes from transfer events",
      "",
      "Audio Track → FFmpeg merging",
      "Processing…  percentage unavailable",
    ],
    [
      "✓ Download finished and final file published",
      "",
      "→ ~/Downloads/ProDownloader/YouTube/",
      "  Me at the zoo [720p].mp4",
      "",
      "100% is reported after successful publication.",
    ],
  ],
  audio: [
    [
      "$ protube",
      "› Choose download type   Audio",
      "› Format                 MP3 · 320k",
      "",
      "Source media is downloaded before conversion.",
    ],
    [
      "[ (/)═══(/) ]  Audio track downloading",
      "━━━━━━━━━╸───────",
      "Downloaded bytes · speed · ETA",
      "",
      "FFmpeg MP3 conversion · Processing…",
      "Writing metadata · Embedding thumbnail",
    ],
    [
      "✓ Audio verified and published",
      "→ ~/Downloads/ProDownloader/Music/",
      "",
      "MP3 / M4A / WAV are available.",
      "Cover art depends on the selected format.",
    ],
  ],
  setup: [
    [
      "$ protube setup",
      "",
      "[ Installed ] yt-dlp",
      "[ Installed ] ffmpeg + ffprobe",
      "[ Missing   ] deno",
      "[ Unverified ] local yt-dlp-ejs",
      "[ Installed ] gallery-dl >= 1.32.20",
    ],
    [
      "INSTALLATION & DEPENDENCY ASSISTANT",
      "",
      "[1] Auto Setup       [2] Manual Setup",
      "[3] Recheck          [4] Skip for Now",
      "[5] Quit",
      "",
      "Only missing requirements are planned.",
    ],
    [
      "✓ Review package plan and confirm",
      "✓ Package manager runs when authorized",
      "✓ Refresh PATH and recheck",
      "",
      "All required dependencies must pass.",
      "No full compiler toolchain for binary users.",
    ],
  ],
  update: [
    [
      "$ protube",
      "ProTube v0.1.10",
      "",
      "Background release discovery is asynchronous.",
      "Settings, history and prompts stay responsive.",
    ],
    [
      "UPDATE AVAILABLE · shown at a prompt boundary",
      "",
      "[U] Update now   [S] Skip   [M] Manual",
      "",
      "$ protube --check-update",
      "$ protube update",
    ],
    [
      "Verify release manifest and SHA-256",
      "Stage replacement · preserve existing executable",
      "Rollback on replacement failure",
      "",
      "Same-release checksums provide integrity.",
      "They are not independent publisher signatures.",
    ],
  ],
};
export function Terminal() {
  const [{ flow, step }, setDemo] = useState<{
    flow: keyof typeof flows;
    step: number;
  }>({ flow: "download", step: 0 });
  const terminalRef = useRef<HTMLDivElement>(null);
  const [active, setActive] = useState(false);
  const reduce = useReducedMotion();
  useEffect(() => {
    const element = terminalRef.current;
    if (!element) return;
    let visible = typeof IntersectionObserver === "undefined";
    const sync = () => setActive(visible && !document.hidden);
    const observer =
      typeof IntersectionObserver === "undefined"
        ? null
        : new IntersectionObserver((entries) => {
            visible = entries[0].isIntersecting;
            sync();
          });
    observer?.observe(element);
    sync();
    document.addEventListener("visibilitychange", sync);
    return () => {
      observer?.disconnect();
      document.removeEventListener("visibilitychange", sync);
    };
  }, []);
  useEffect(() => {
    if (!active || reduce) return;
    const order = ["download", "audio", "setup", "update"] as const;
    const timer = setInterval(() => {
      setDemo((current) =>
        current.step + 1 < flows[current.flow].length
          ? { ...current, step: current.step + 1 }
          : {
              flow: order[(order.indexOf(current.flow) + 1) % order.length],
              step: 0,
            },
      );
    }, 900);
    return () => clearInterval(timer);
  }, [active, reduce, flow]);
  return (
    <div
      ref={terminalRef}
      className="terminal"
      role="region"
      aria-label="Interactive ProTube simulation"
    >
      <div className="terminal-chrome">
        <span className="window-dots">
          <i />
          <i />
          <i />
        </span>
        <span>protube — download studio</span>
        <span className="sim-label">SIMULATION</span>
      </div>
      <div className="terminal-tabs" role="group" aria-label="Demonstration">
        {(["download", "audio", "setup", "update"] as const).map((k) => (
          <button
            key={k}
            aria-pressed={flow === k}
            onClick={() => {
              setDemo({ flow: k, step: 0 });
            }}
          >
            {k === "download" ? "Video" : k[0].toUpperCase() + k.slice(1)}
          </button>
        ))}
      </div>
      <div className="terminal-screen">
        <pre
          className="ascii"
          aria-hidden="true"
        >{`██▀▀▄ ██▀▀▄ ▄█▀▀▄ ▀▀██▀ ██  █ ██▀▀▄ ██▀▀▀
██▄▄▀ ██▄▄▀ ██  █   ██  ██  █ ██▄▄▀ ██▄▄
██    ██▀▄  ██  █   ██  ██  █ ██  █ ██
▀▀    ▀▀  ▀  ▀▀▀    ▀▀   ▀▀▀  ▀▀▀▀  ▀▀▀▀▀`}</pre>
        <div className="terminal-output" aria-live="off">
          {flows[flow][step].map((line, i) => (
            <div
              className={
                line.startsWith("✓")
                  ? "success"
                  : line.startsWith("$")
                    ? "terminal-prompt"
                    : ""
              }
              key={i}
            >
              {line || "\u00a0"}
            </div>
          ))}
        </div>
      </div>
      <div className="terminal-controls">
        <span>
          Example workflow · {step + 1}/{flows[flow].length}
        </span>
      </div>
    </div>
  );
}

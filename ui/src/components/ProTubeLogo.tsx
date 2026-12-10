import { useEffect, useState } from "react";

const WING_GLYPHS = ["*", "+", "0", "1", "·", "✦"];

export function ProTubeLogo() {
  const [tick, setTick] = useState(0);

  useEffect(() => {
    const id = setInterval(() => setTick((t) => (t + 1) % 12), 180);
    return () => clearInterval(id);
  }, []);

  const g1 = WING_GLYPHS[tick % WING_GLYPHS.length];
  const g2 = WING_GLYPHS[(tick + 2) % WING_GLYPHS.length];

  return (
    <div className="flex items-center gap-3 select-none">
      <div className="relative rounded-xl border border-white/15 bg-black px-2.5 py-1.5 shadow-[0_0_25px_rgba(56,189,248,0.18)]">
        <pre className="font-mono text-[9px] leading-[9px] tracking-tighter">
          <span className="text-cyan-400">{`${g1}▄██▄`}</span>
          <span className="text-amber-300">{" ▄█▄ "}</span>
          <span className="text-fuchsia-400">{`▄██▄${g2}`}</span>
          {"\n"}
          <span className="text-sky-300">{" ▀███"}</span>
          <span className="text-white">{"▄███▄"}</span>
          <span className="text-pink-400">{"███▀ "}</span>
          {"\n"}
          <span className="text-indigo-400">{"   ▀█"}</span>
          <span className="text-cyan-200">{"▀ █ ▀"}</span>
          <span className="text-rose-400">{"█▀   "}</span>
        </pre>
      </div>
      <div>
        <div className="flex items-center gap-2">
          <span className="text-base sm:text-lg font-bold tracking-tight bg-gradient-to-r from-cyan-300 via-white to-pink-400 bg-clip-text text-transparent">
            ProTube
          </span>
          <span className="text-[10px] font-mono uppercase px-1.5 py-0.5 rounded border border-cyan-500/30 bg-cyan-500/10 text-cyan-300">
            MEDIA STUDIO
          </span>
        </div>
        <p className="text-[11px] text-zinc-400">
          YouTube · Playlists · YT Music · Instagram · X
        </p>
      </div>
    </div>
  );
}

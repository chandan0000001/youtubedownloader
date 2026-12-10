import { useEffect, useRef } from "react";

export type AsciiScene = "medusa" | "hermes" | "butterfly" | "rocket";

interface Props {
  scene: AsciiScene;
  isActive: boolean;
  progressPercent?: number;
  speedText?: string | null;
}

const RAMP = " .:-=+*#%@01";

export function AsciiCanvas({
  scene,
  isActive,
  progressPercent = 0,
  speedText,
}: Props) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    let rafId = 0;
    let start = performance.now();
    let lastDraw = 0;

    const resize = () => {
      const parent = canvas.parentElement;
      if (!parent) return;
      const dpr = Math.min(window.devicePixelRatio || 1, 2);
      const w = parent.clientWidth;
      const h = parent.clientHeight;
      canvas.width = Math.max(1, Math.floor(w * dpr));
      canvas.height = Math.max(1, Math.floor(h * dpr));
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    };

    resize();
    window.addEventListener("resize", resize);

    const draw = (now: number) => {
      rafId = requestAnimationFrame(draw);
      if (now - lastDraw < 42) return; // ~24 fps smooth glyph field
      lastDraw = now;

      const parent = canvas.parentElement;
      if (!parent) return;
      const width = parent.clientWidth;
      const height = parent.clientHeight;

      ctx.fillStyle = "#000000";
      ctx.fillRect(0, 0, width, height);

      const cellW = width < 640 ? 9 : 10;
      const cellH = width < 640 ? 12 : 13;
      const cols = Math.floor(width / cellW);
      const rows = Math.floor(height / cellH);
      const t = ((now - start) / 1000) * (isActive ? 1.85 : 1.0);

      ctx.font = `${cellH - 2}px ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace`;
      ctx.textBaseline = "top";

      for (let r = 0; r < rows; r++) {
        const ny = (r / Math.max(1, rows - 1)) * 2 - 1; // -1..1
        for (let c = 0; c < cols; c++) {
          const nx = (c / Math.max(1, cols - 1)) * 2 - 1; // -1..1
          let intensity = 0;
          let hue = 195;
          let sat = 88;
          let light = 65;

          if (scene === "medusa") {
            // Inspired by media_1.mp4: pulsing cyan/blue dome + magenta core + trailing tentacles
            const pulse = 0.9 + 0.14 * Math.sin(t * 2.2);
            const bellX = nx / (0.46 * pulse);
            const bellY = (ny + 0.28) / 0.44;
            const dBell = bellX * bellX + bellY * bellY;
            if (ny < 0.02 && dBell < 1.35) {
              const shell = Math.exp(-Math.pow(dBell - 0.65, 2) * 2.4) + Math.exp(-dBell * 2.2) * 0.7;
              intensity = shell * (0.75 + 0.25 * Math.sin(nx * 9 + t * 2));
              const core = Math.exp(-((nx * 3.6) ** 2 + ((ny + 0.24) * 4.5) ** 2));
              hue = core > 0.35 ? 320 : 192 + ny * 35;
              sat = 95;
              light = 52 + intensity * 30;
            } else if (ny >= -0.05) {
              // 8 flowing tentacles
              let tent = 0;
              for (let k = 0; k < 8; k++) {
                const base = -0.34 + (k / 7) * 0.68;
                const sway = base + Math.sin(ny * 4.2 - t * 2.1 + k * 0.9) * 0.11 * (ny + 0.2);
                const dist = Math.abs(nx - sway);
                tent += Math.exp(-dist * dist * 460) * Math.max(0, 1 - ny * 0.55);
              }
              intensity = Math.min(1, tent) * (0.65 + 0.35 * Math.sin(ny * 10 - t * 3));
              hue = 198 + Math.sin(nx * 4 + t) * 40 + (ny > 0.3 ? 110 : 0);
              sat = 85;
              light = 45 + intensity * 32;
            }
            // Ambient stars
            if (intensity < 0.08 && ((c * 73 + r * 137) % 199) === 0) {
              intensity = 0.22 + 0.12 * Math.sin(t * 2 + c);
              hue = 210;
              light = 70;
            }
          } else if (scene === "hermes") {
            // Inspired by classical Hermes/Athena halftone & luminous ASCII statue pillars
            const pillar = Math.exp(-((nx * 2.6) ** 2)) * 0.45;
            const wingL = Math.exp(-(((nx + 0.42 + ny * 0.25) * 3.4) ** 2 + ((ny + 0.15) * 2.8) ** 2));
            const wingR = Math.exp(-(((nx - 0.42 - ny * 0.25) * 3.4) ** 2 + ((ny + 0.15) * 2.8) ** 2));
            const crest = Math.exp(-(((nx * 5.2) ** 2) + ((ny + 0.35) * 2.4) ** 2));
            const shimmer = 0.8 + 0.2 * Math.sin(nx * 8 - ny * 5 + t * 2.4);
            intensity = Math.min(1, (pillar + wingL * 0.9 + wingR * 0.9 + crest) * shimmer);
            hue = crest > 0.35 ? 42 : nx < 0 ? 338 : 230;
            sat = 88;
            light = 48 + intensity * 34;
          } else if (scene === "butterfly") {
            // Inspired by media_3.mp4: pink/white twinkling ASCII butterfly + drifting blossom trail
            const flap = 0.55 + 0.45 * Math.abs(Math.sin(t * 2.7));
            const wx = Math.abs(nx) / Math.max(0.25, flap);
            const upperWing = Math.exp(-(((wx - 0.34) * 3.2) ** 2 + ((ny + 0.22) * 3.1) ** 2));
            const lowerWing = Math.exp(-(((wx - 0.24) * 3.8) ** 2 + ((ny - 0.22) * 3.5) ** 2)) * 0.85;
            const body = Math.exp(-((nx * 14) ** 2 + (ny * 2.4) ** 2));
            const trail = Math.exp(-((nx - ny * 0.7 - 0.1) ** 2 * 18)) * (((c * 31 + r * 17 + Math.floor(t * 6)) % 5) === 0 ? 0.6 : 0.1);
            intensity = Math.min(1, upperWing + lowerWing + body + trail);
            hue = body > 0.3 ? 45 : 322 + Math.sin(wx * 5 + t) * 22;
            sat = body > 0.3 ? 30 : 92;
            light = 52 + intensity * 36;
          } else {
            // Rocket: inspired by photo_2026-12-03_11-31-44.jpg (iridescent diagonal particle jet)
            const u = (nx - ny) * 0.707;
            const v = (nx + ny) * 0.707;
            const hull = u > -0.25 && u < 0.75 ? Math.exp(-((v * 5.2) ** 2)) * (1 - Math.max(0, u) * 0.7) : 0;
            const fins = Math.abs(u + 0.15) < 0.25 ? Math.exp(-(((Math.abs(v) - 0.22) * 8) ** 2)) * 0.8 : 0;
            const plume = u <= -0.1 ? Math.exp(-((v * (3.2 + Math.abs(u) * 2)) ** 2)) * Math.exp(u * 1.4) : 0;
            const grain = 0.65 + 0.35 * Math.sin(c * 1.9 + r * 2.3 - t * 6);
            intensity = Math.min(1, (hull + fins + plume) * grain);
            hue = u < -0.1 ? 18 + Math.sin(v * 12 + t * 4) * 25 : 205 + v * 140;
            sat = 95;
            light = 50 + intensity * 35;
          }

          if (intensity < 0.12) continue;

          const charIdx = Math.min(
            RAMP.length - 1,
            Math.max(1, Math.floor(intensity * (RAMP.length - 1)))
          );
          const ch = RAMP[charIdx];
          ctx.fillStyle = `hsla(${hue.toFixed(0)}, ${sat}%, ${Math.min(92, light).toFixed(0)}%, ${Math.min(0.95, 0.25 + intensity * 0.85).toFixed(2)})`;
          ctx.fillText(ch, c * cellW, r * cellH);
        }
      }

      // Subtle HUD overlay in corner (like media_1.mp4 telemetry)
      ctx.fillStyle = "rgba(226, 232, 240, 0.55)";
      ctx.font = "10px ui-monospace, monospace";
      const hz = isActive ? "1.85 Hz" : "0.50 Hz";
      const rightHud = isActive
        ? `ACTIVE · ${progressPercent.toFixed(0)}%${speedText ? ` · ${speedText}` : ""}`
        : "READY · GLYPH FIELD";
      ctx.fillText(`HERMES // ${scene.toUpperCase()} · PULSE ${hz}`, 12, height - 18);
      const metrics = ctx.measureText(rightHud);
      ctx.fillText(rightHud, Math.max(12, width - metrics.width - 12), height - 18);
    };

    rafId = requestAnimationFrame(draw);
    return () => {
      cancelAnimationFrame(rafId);
      window.removeEventListener("resize", resize);
    };
  }, [scene, isActive, progressPercent, speedText]);

  return (
    <canvas
      ref={canvasRef}
      className="w-full h-full block pointer-events-none"
      aria-hidden="true"
    />
  );
}

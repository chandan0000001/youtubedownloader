import { useEffect, useRef, useState } from "react";
import { Player, type PlayerRef } from "@remotion/player";
import {
  AbsoluteFill,
  interpolate,
  spring,
  useCurrentFrame,
  useVideoConfig,
} from "remotion";

type SceneProps = { kind: "install" | "security"; platform: string };
/** Frame-driven vector composition. It makes no requests and contains no job telemetry. */
export function DistributionScene({ kind, platform }: SceneProps) {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const steps =
    kind === "security"
      ? [
          "Supported URL",
          "Validated request",
          "Private staging",
          "Your destination",
        ]
      : [
          "Release binary",
          "Integrity check",
          "User installation",
          "Dependency check",
        ];
  const active = Math.min(3, Math.floor(frame / 55));
  return (
    <AbsoluteFill
      data-frame={frame}
      style={{
        backgroundColor: kind === "security" ? "#e3e6f1" : "#dcf1e7",
        color: "#183f36",
        fontFamily: "Manrope, sans-serif",
        padding: 42,
      }}
    >
      <div
        style={{
          display: "flex",
          justifyContent: "space-between",
          fontSize: 16,
          fontWeight: 650,
        }}
      >
        <span>ProTube / {platform}</span>
        <span>
          {kind === "security" ? "REQUEST → FILE" : "BINARY → YOUR MACHINE"}
        </span>
      </div>
      <div
        style={{
          position: "absolute",
          top: 103,
          left: 42,
          right: 42,
          height: 250,
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
        }}
      >
        <svg
          viewBox="0 0 816 70"
          style={{
            position: "absolute",
            top: 57,
            left: 0,
            width: "100%",
            height: 70,
          }}
          aria-hidden="true"
        >
          <path d="M65 35H751" stroke="#9cafaa" strokeWidth="2" />
          <path
            d="M65 35H751"
            stroke="#246c57"
            strokeWidth="3"
            strokeDasharray="686"
            strokeDashoffset={interpolate(frame, [0, 165], [686, 0], {
              extrapolateRight: "clamp",
            })}
          />
        </svg>
        {steps.map((label, i) => (
          <div
            key={label}
            style={{
              position: "relative",
              width: 170,
              display: "flex",
              alignItems: "center",
              flexDirection: "column",
              gap: 24,
              translate: `0px ${interpolate(spring({ frame: Math.max(0, frame - i * 7), fps, config: { damping: 200 } }), [0, 1], [16, 0])}px`,
            }}
          >
            <div
              style={{
                width: 102,
                height: 112,
                borderRadius: 22,
                backgroundColor: active >= i ? "#184f43" : "#f6faf7",
                color: active >= i ? "#d9f4e6" : "#527168",
                display: "grid",
                placeItems: "center",
                scale: interpolate(
                  spring({
                    frame: Math.max(0, frame - i * 55),
                    fps,
                    config: { damping: 18, stiffness: 100 },
                  }),
                  [0, 1],
                  [0.94, 1],
                ),
              }}
            >
              <svg
                width="45"
                height="45"
                viewBox="0 0 32 32"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.8"
                aria-hidden="true"
              >
                {active > i ? (
                  <path d="m7 16 6 6L25 9" />
                ) : i === 0 ? (
                  <>
                    <path d="M9 3h10l6 6v20H7V3h2M18 3v8h7" />
                    <path d="M12 17h8M12 22h6" />
                  </>
                ) : i === 1 ? (
                  <>
                    <path d="m16 3 11 5v8c0 7-11 13-11 13S5 23 5 16V8z" />
                    <path d="m11 16 4 4 7-8" />
                  </>
                ) : i === 2 ? (
                  <>
                    <rect x="3" y="5" width="26" height="18" rx="2" />
                    <path d="M11 28h10M16 23v5" />
                  </>
                ) : (
                  <>
                    <path d="m8 8 6 6-6 6M18 21h8" />
                    <rect x="2" y="3" width="28" height="26" rx="3" />
                  </>
                )}
              </svg>
            </div>
            <span
              style={{ fontSize: 18, fontWeight: 700, textAlign: "center" }}
            >
              {label}
            </span>
          </div>
        ))}
      </div>
      <div
        style={{
          position: "absolute",
          left: 42,
          right: 42,
          bottom: 34,
          paddingTop: 22,
          borderTop: "1px solid #a5bdb2",
          display: "flex",
          justifyContent: "space-between",
          fontSize: 15,
        }}
      >
        <span>
          {kind === "security"
            ? "Platform-specific protections. Documented limitations."
            : "No developer toolchain for precompiled binaries."}
        </span>
        <span>Illustration</span>
      </div>
    </AbsoluteFill>
  );
}
export default function DistributionComposition(props: SceneProps) {
  const [instance, setInstance] = useState<PlayerRef | null>(null);
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const element = root.current;
    if (!element || !instance) return;
    let visible = false;
    const sync = () => {
      if (visible && !document.hidden) instance.play();
      else instance.pause();
    };
    const observer = new IntersectionObserver(
      ([entry]) => {
        visible = entry.isIntersecting;
        sync();
      },
      { threshold: 0.15 },
    );
    observer.observe(element);
    document.addEventListener("visibilitychange", sync);
    return () => {
      observer.disconnect();
      document.removeEventListener("visibilitychange", sync);
      instance.pause();
    };
  }, [instance]);
  return (
    <div ref={root} className="remotion-illustration" aria-hidden="true">
      <Player
        ref={setInstance}
        component={DistributionScene}
        inputProps={props}
        durationInFrames={240}
        fps={30}
        compositionWidth={900}
        compositionHeight={430}
        loop
        controls={false}
        numberOfSharedAudioTags={0}
        clickToPlay={false}
        doubleClickToFullscreen={false}
        spaceKeyToPlayOrPause={false}
        style={{ width: "100%" }}
      />
    </div>
  );
}

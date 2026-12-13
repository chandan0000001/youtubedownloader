import { useEffect, useRef, useState } from "react";
const clips = {
  risk: {
    video: "/media/privacy/risk-5e16308774f7.mp4",
    poster: "/media/privacy/risk-5e16308774f7.webp",
    alt: "Sly-cat reaction from the supplied asset pack",
    title: "The wrong click?",
    caption: "An untrusted page or download can put your device at risk.",
  },
  control: {
    video: "/media/privacy/control-350efbc9f8e6.mp4",
    poster: "/media/privacy/control-350efbc9f8e6.webp",
    alt: "Relaxed reaction from the supplied asset pack",
    title: "Your machine. Your call.",
    caption: "Run the app locally. Choose the source and destination.",
  },
};
export function PrivacyReaction({
  kind,
  active,
}: {
  kind: keyof typeof clips;
  active: boolean;
}) {
  const root = useRef<HTMLDivElement>(null);
  const video = useRef<HTMLVideoElement>(null);
  const [load, setLoad] = useState(false);
  const clip = clips[kind];
  useEffect(() => {
    const element = root.current;
    const player = video.current;
    if (!element || !player) return;
    const reduce = window.matchMedia("(prefers-reduced-motion: reduce)");
    const saveData = (
      navigator as Navigator & { connection?: { saveData?: boolean } }
    ).connection?.saveData;
    let near = false;
    let visible = false;
    const sync = () => {
      if (near && !reduce.matches && !saveData) setLoad(true);
      if (
        active &&
        visible &&
        !document.hidden &&
        !reduce.matches &&
        !saveData
      ) {
        void player.play().catch(() => {
          /* Keep the static poster if playback is unavailable. */
        });
      } else player.pause();
    };
    const warm = new IntersectionObserver(
      ([entry]) => {
        near = entry.isIntersecting;
        sync();
      },
      { rootMargin: "300px" },
    );
    const view = new IntersectionObserver(
      ([entry]) => {
        visible = entry.isIntersecting;
        sync();
      },
      { threshold: 0.15 },
    );
    warm.observe(element);
    view.observe(element);
    if (active) player.currentTime = 0;
    player.addEventListener("loadeddata", sync);
    document.addEventListener("visibilitychange", sync);
    reduce.addEventListener("change", sync);
    return () => {
      player.pause();
      warm.disconnect();
      view.disconnect();
      player.removeEventListener("loadeddata", sync);
      document.removeEventListener("visibilitychange", sync);
      reduce.removeEventListener("change", sync);
    };
  }, [active]);
  return (
    <div
      ref={root}
      className={`privacy-reaction reaction-${kind}`}
      data-active={active}
    >
      <div className="privacy-reaction-media">
        <img
          src={clip.poster}
          alt={clip.alt}
          width="320"
          height="320"
          loading="lazy"
        />
        <video
          ref={video}
          src={load ? clip.video : undefined}
          poster={clip.poster}
          width="320"
          height="320"
          preload="metadata"
          muted
          loop
          playsInline
          aria-hidden="true"
          tabIndex={-1}
          disablePictureInPicture
        />
        <span>{kind === "risk" ? "Risk example" : "Local control"}</span>
      </div>
      <strong>{clip.title}</strong>
      <p>{clip.caption}</p>
    </div>
  );
}

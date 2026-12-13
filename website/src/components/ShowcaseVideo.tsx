import { useEffect, useRef, useState } from "react";
import { Link } from "react-router-dom";
import type Hls from "hls.js";
import { showcaseMedia } from "../showcase-media";

export function ShowcaseVideo({ full = false }: { full?: boolean }) {
  const videoRef = useRef<HTMLVideoElement>(null);
  const [blocked, setBlocked] = useState(false);
  const [failed, setFailed] = useState(false);
  const [frameReady, setFrameReady] = useState(false);

  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)");
    const connection = (
      navigator as Navigator & {
        connection?: EventTarget & { saveData?: boolean };
      }
    ).connection;
    let visible = false;
    let nearby = false;
    let scrolled = window.scrollY > 0;
    let hasBeenVisible = false;
    let disposed = false;
    let stopped = false;
    let ready = false;
    let loading = false;
    let initialization: Promise<void> | undefined;
    let hls: Hls | undefined;
    const allowed = () =>
      !disposed &&
      !stopped &&
      !document.hidden &&
      !reducedMotion.matches &&
      !connection?.saveData;
    const shouldPlay = () => allowed() && visible;
    const shouldPrepare = () =>
      allowed() && (visible || (nearby && scrolled && !hasBeenVisible));
    const pause = () => {
      video.pause();
      hls?.stopLoad();
      loading = false;
    };
    const fail = () => {
      if (disposed) return;
      stopped = true;
      pause();
      setFailed(true);
      setFrameReady(false);
    };
    const startPosition = () =>
      Number.isFinite(video.duration)
        ? Math.min(
            full ? 0 : showcaseMedia.startAt,
            Math.max(0, video.duration - 1),
          )
        : full
          ? 0
          : showcaseMedia.startAt;
    const onMetadata = () => {
      if (video.currentTime < startPosition())
        video.currentTime = startPosition();
    };
    video.muted = true;
    video.defaultMuted = true;

    const initialize = async () => {
      // Warm only after scrolling toward the preview, never on initial load.
      const { default: HlsEngine } = await import("hls.js");
      if (!shouldPrepare()) {
        initialization = undefined;
        return;
      }
      if (!HlsEngine.isSupported()) {
        if (video.canPlayType("application/vnd.apple.mpegurl")) {
          video.src = showcaseMedia.stream;
          ready = true;
        } else fail();
        return;
      }
      hls = new HlsEngine({
        autoStartLoad: false,
        startPosition: full ? 0 : showcaseMedia.startAt,
        enableWorker: true,
        capLevelToPlayerSize: true,
        maxBufferLength: 4,
        maxMaxBufferLength: 4,
        maxBufferSize: 16 * 1024 * 1024,
        backBufferLength: full ? 6 : 24,
      });
      hls.on(HlsEngine.Events.MANIFEST_PARSED, () => {
        // Start near 480p, then leave adaptation free to improve quality.
        if (hls) {
          const levels = hls.levels
            .map((level, index) => ({ height: level.height, index }))
            .filter((level) => level.height > 0);
          levels.sort(
            (a, b) => Math.abs(a.height - 480) - Math.abs(b.height - 480),
          );
          hls.startLevel = levels[0]?.index ?? 0;
        }
        ready = true;
        loading = false;
        syncPlayback();
      });
      hls.on(HlsEngine.Events.ERROR, (_event, data) => {
        if (data.fatal) fail();
      });
      hls.attachMedia(video);
      loading = true;
      hls.loadSource(showcaseMedia.stream);
    };
    const syncPlayback = () => {
      if (!shouldPrepare()) {
        pause();
        return;
      }
      if (!initialization) {
        initialization = initialize();
        void initialization.then(syncPlayback).catch(fail);
        return;
      }
      if (!ready) {
        // stopLoad() also aborts an in-flight manifest. Re-entering must restart
        // that request instead of waiting forever on the cancelled source.
        if (hls && !loading) {
          loading = true;
          hls.loadSource(showcaseMedia.stream);
        }
        return;
      }
      if (video.ended) video.currentTime = startPosition();
      if (hls) {
        hls.config.maxBufferLength = visible ? 12 : 4;
        hls.config.maxMaxBufferLength = visible ? 24 : 4;
        if (!loading) {
          hls.startLoad(Math.max(video.currentTime, startPosition()));
          loading = true;
        }
      }
      if (!shouldPlay()) {
        video.pause();
        return;
      }
      if (!video.paused) return;
      void video
        .play()
        .then(() => {
          // A pending play() may complete after a scroll, tab switch or unmount.
          if (!shouldPlay()) pause();
        })
        .catch((error: unknown) => {
          if (
            !shouldPlay() ||
            (error instanceof DOMException && error.name === "AbortError")
          )
            return;
          if (
            error instanceof DOMException &&
            error.name === "NotAllowedError"
          ) {
            stopped = true;
            pause();
            setBlocked(true);
            setFrameReady(false);
          } else fail();
        });
    };
    const onFrameAvailable = () => {
      // loadeddata guarantees the first decoded frame, not merely a manifest.
      if (
        disposed ||
        video.paused ||
        video.readyState < HTMLMediaElement.HAVE_CURRENT_DATA ||
        video.currentTime < startPosition()
      )
        return;
      setFrameReady(true);
    };
    const onPreviewTime = () => {
      if (
        !full &&
        shouldPlay() &&
        video.currentTime >= startPosition() + showcaseMedia.previewSeconds
      ) {
        video.currentTime = startPosition();
      }
    };
    const onEnded = () => {
      if (!shouldPlay()) return;
      video.currentTime = startPosition();
      syncPlayback();
    };
    const observer =
      typeof IntersectionObserver === "undefined"
        ? null
        : new IntersectionObserver(
            (entries) => {
              const entry = entries[0];
              visible = entry.isIntersecting && entry.intersectionRatio >= 0.35;
              if (visible) hasBeenVisible = true;
              syncPlayback();
            },
            { threshold: [0, 0.35, 0.7] },
          );
    const warmObserver =
      typeof IntersectionObserver === "undefined"
        ? null
        : new IntersectionObserver(
            ([entry]) => {
              nearby = entry.isIntersecting;
              syncPlayback();
            },
            {
              rootMargin: `${Math.max(1000, window.innerHeight + 400)}px 0px`,
              threshold: 0,
            },
          );
    const onFirstScroll = () => {
      scrolled = true;
      syncPlayback();
    };
    observer?.observe(video);
    warmObserver?.observe(video);
    window.addEventListener("scroll", onFirstScroll, {
      passive: true,
      once: true,
    });
    video.addEventListener("error", fail);
    video.addEventListener("loadedmetadata", onMetadata);
    video.addEventListener("loadeddata", onFrameAvailable);
    video.addEventListener("seeked", onFrameAvailable);
    video.addEventListener("ended", onEnded);
    video.addEventListener("timeupdate", onPreviewTime);
    video.addEventListener("playing", onFrameAvailable);
    document.addEventListener("visibilitychange", syncPlayback);
    reducedMotion.addEventListener("change", syncPlayback);
    connection?.addEventListener?.("change", syncPlayback);
    return () => {
      disposed = true;
      observer?.disconnect();
      warmObserver?.disconnect();
      window.removeEventListener("scroll", onFirstScroll);
      video.removeEventListener("error", fail);
      video.removeEventListener("loadedmetadata", onMetadata);
      video.removeEventListener("loadeddata", onFrameAvailable);
      video.removeEventListener("seeked", onFrameAvailable);
      video.removeEventListener("ended", onEnded);
      video.removeEventListener("timeupdate", onPreviewTime);
      video.removeEventListener("playing", onFrameAvailable);
      document.removeEventListener("visibilitychange", syncPlayback);
      reducedMotion.removeEventListener("change", syncPlayback);
      connection?.removeEventListener?.("change", syncPlayback);
      pause();
      hls?.destroy();
      video.removeAttribute("src");
      video.load();
    };
  }, [full]);

  return (
    <section
      className="container showcase-section"
      aria-labelledby="showcase-heading"
    >
      <div className="section-heading">
        <div>
          <h2 id="showcase-heading">
            {full
              ? "Watch the full recording."
              : "A quick look. Then make it yours."}
          </h2>
        </div>
        <p>
          {full
            ? "The original recorded demonstration. Interface details may differ from the current release."
            : "From a supported link to a file on your machine. See the terminal, browser studio and download workflow in action."}
        </p>
      </div>
      <div className="showcase-player" data-ready={frameReady}>
        <video
          ref={videoRef}
          width="1920"
          height="1080"
          poster={showcaseMedia.loadingStill}
          preload="none"
          muted
          playsInline
          controls={false}
          disablePictureInPicture
          disableRemotePlayback
          aria-hidden="true"
          onPlay={() => setBlocked(false)}
        />
        <div className="showcase-loading" aria-hidden="true">
          <img
            src={showcaseMedia.loadingStill}
            width="1280"
            height="720"
            alt=""
            loading="lazy"
            decoding="async"
            draggable={false}
          />
        </div>
      </div>
      {!full && (
        <div className="showcase-caption">
          <span>Recorded demonstration · earlier interface</span>
          <Link className="text-link" to="/showcase">
            Watch the full walkthrough →
          </Link>
        </div>
      )}
      <p className="sr-only" id="showcase-playback-help">
        {failed
          ? "The preview could not load. The poster remains available."
          : blocked
            ? "Automatic playback was blocked by your browser. The poster remains available."
            : "Silent automatic walkthrough. Pauses outside the viewport and respects reduced-motion and data-saving preferences."}
      </p>
    </section>
  );
}

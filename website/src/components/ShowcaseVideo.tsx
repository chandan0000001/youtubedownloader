import { useEffect, useRef, useState } from "react";
import type Hls from "hls.js";
import { showcaseMedia } from "../showcase-media";

export function ShowcaseVideo() {
  const videoRef = useRef<HTMLVideoElement>(null);
  const [blocked, setBlocked] = useState(false);
  const [failed, setFailed] = useState(false);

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
        enableWorker: true,
        capLevelToPlayerSize: true,
        maxBufferLength: 4,
        maxMaxBufferLength: 4,
        maxBufferSize: 16 * 1024 * 1024,
        backBufferLength: 6,
      });
      hls.on(HlsEngine.Events.MANIFEST_PARSED, () => {
        ready = true;
        syncPlayback();
      });
      hls.on(HlsEngine.Events.ERROR, (_event, data) => {
        if (data.fatal) fail();
      });
      hls.attachMedia(video);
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
      if (!ready) return;
      if (hls) {
        hls.config.maxBufferLength = visible ? 12 : 4;
        hls.config.maxMaxBufferLength = visible ? 24 : 4;
        if (!loading) {
          hls.startLoad();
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
          } else fail();
        });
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
            { rootMargin: "600px 0px", threshold: 0 },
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
    document.addEventListener("visibilitychange", syncPlayback);
    reducedMotion.addEventListener("change", syncPlayback);
    connection?.addEventListener?.("change", syncPlayback);
    return () => {
      disposed = true;
      observer?.disconnect();
      warmObserver?.disconnect();
      window.removeEventListener("scroll", onFirstScroll);
      video.removeEventListener("error", fail);
      document.removeEventListener("visibilitychange", syncPlayback);
      reducedMotion.removeEventListener("change", syncPlayback);
      connection?.removeEventListener?.("change", syncPlayback);
      pause();
      hls?.destroy();
      video.removeAttribute("src");
      video.load();
    };
  }, []);

  return (
    <section
      className="container showcase-section"
      aria-labelledby="showcase-heading"
    >
      <div className="section-heading">
        <div>
          <h2 id="showcase-heading">See ProTube in motion.</h2>
        </div>
        <p>
          A two-minute tour of the terminal, browser studio, and download
          engine. A demonstration, with no live downloads.
        </p>
      </div>
      <div className="showcase-player">
        <video
          ref={videoRef}
          width="1920"
          height="1080"
          poster={showcaseMedia.poster}
          preload="none"
          muted
          playsInline
          controls={false}
          loop
          disablePictureInPicture
          disableRemotePlayback
          aria-hidden="true"
          onPlay={() => setBlocked(false)}
        />
      </div>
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

import { useEffect, useRef, useState } from "react";
import type Hls from "hls.js";
import { showcaseMedia } from "../showcase-media";

export function ShowcaseVideo() {
  const videoRef = useRef<HTMLVideoElement>(null);
  const [blocked, setBlocked] = useState(false);
  const [failed, setFailed] = useState(false);
  const [frameReady, setFrameReady] = useState(false);
  const [animateLoader, setAnimateLoader] = useState(false);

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
    let frameAvailable = false;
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
      setAnimateLoader(false);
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
      setAnimateLoader(shouldPlay() && !frameAvailable);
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
            setAnimateLoader(false);
          } else fail();
        });
    };
    const onFrameAvailable = () => {
      // loadeddata guarantees the first decoded frame, not merely a manifest.
      if (disposed || video.readyState < HTMLMediaElement.HAVE_CURRENT_DATA)
        return;
      frameAvailable = true;
      setFrameReady(true);
      setAnimateLoader(false);
    };
    const onBuffering = () => {
      if (
        !shouldPlay() ||
        video.readyState >= HTMLMediaElement.HAVE_FUTURE_DATA
      )
        return;
      frameAvailable = false;
      setFrameReady(false);
      setAnimateLoader(true);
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
    video.addEventListener("loadeddata", onFrameAvailable);
    video.addEventListener("playing", onFrameAvailable);
    video.addEventListener("waiting", onBuffering);
    document.addEventListener("visibilitychange", syncPlayback);
    reducedMotion.addEventListener("change", syncPlayback);
    connection?.addEventListener?.("change", syncPlayback);
    return () => {
      disposed = true;
      observer?.disconnect();
      warmObserver?.disconnect();
      window.removeEventListener("scroll", onFirstScroll);
      video.removeEventListener("error", fail);
      video.removeEventListener("loadeddata", onFrameAvailable);
      video.removeEventListener("playing", onFrameAvailable);
      video.removeEventListener("waiting", onBuffering);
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
          loop
          disablePictureInPicture
          disableRemotePlayback
          aria-hidden="true"
          onPlay={() => setBlocked(false)}
        />
        <div className="showcase-loading" aria-hidden="true">
          <picture>
            <source
              type="image/webp"
              srcSet={
                animateLoader
                  ? showcaseMedia.loadingAnimation
                  : showcaseMedia.loadingStill
              }
            />
            <img
              src={
                animateLoader
                  ? showcaseMedia.loadingGif
                  : showcaseMedia.loadingStill
              }
              width="160"
              height="200"
              alt=""
              loading="lazy"
              decoding="async"
              draggable={false}
            />
          </picture>
        </div>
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

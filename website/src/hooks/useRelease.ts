import { useCallback, useEffect, useState } from "react";
import { fallback, fetchRelease, parseRelease } from "../release";
import type { Release } from "../release";

export type ReleaseState = {
  release: Release;
  status: "loading" | "live" | "cached" | "fallback";
  retry: () => void;
};

const CACHE_KEY = "protube-release";
const CACHE_TTL_MS = 3_600_000;

function isAtLeastFallback(candidate: Release): boolean {
  return (
    candidate.version.localeCompare(fallback.version, "en", {
      numeric: true,
    }) >= 0
  );
}

export function useRelease(): ReleaseState {
  const [release, setRelease] = useState<Release>(fallback);
  const [status, setStatus] = useState<ReleaseState["status"]>("loading");
  const [attempt, setAttempt] = useState(0);

  const retry = useCallback(() => {
    setAttempt((x) => x + 1);
  }, []);

  useEffect(() => {
    let active = true;
    const controller = new AbortController();

    try {
      const cache = JSON.parse(localStorage.getItem(CACHE_KEY) || "null");
      if (
        cache &&
        Date.now() - cache.saved >= 0 &&
        Date.now() - cache.saved < CACHE_TTL_MS &&
        attempt === 0
      ) {
        const cachedRelease = parseRelease(cache.raw);
        if (isAtLeastFallback(cachedRelease)) {
          setRelease(cachedRelease);
          setStatus("cached");
          return () => {
            active = false;
            controller.abort();
          };
        }
      }
    } catch {
      /* Storage is optional. */
    }

    setStatus("loading");
    fetchRelease(controller.signal)
      .then((r) => {
        if (!active) return;
        const chosen = isAtLeastFallback(r) ? r : fallback;
        setRelease(chosen);
        setStatus("live");
        try {
          localStorage.setItem(
            CACHE_KEY,
            JSON.stringify({
              saved: Date.now(),
              raw: { ...chosen, tag_name: chosen.version },
            }),
          );
        } catch {
          /* Private browsing may block storage. */
        }
      })
      .catch(() => {
        if (active && !controller.signal.aborted) {
          setRelease(fallback);
          setStatus("fallback");
        }
      });

    return () => {
      active = false;
      controller.abort();
    };
  }, [attempt]);

  return { release, status, retry };
}

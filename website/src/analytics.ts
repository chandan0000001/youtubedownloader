import type { BeforeSendEvent } from "@vercel/analytics/react";
import { routePaths } from "./config.ts";
export function sanitizeAnalytics(
  event: BeforeSendEvent,
): BeforeSendEvent | null {
  if (event.type !== "pageview") return null;
  try {
    const url = new URL(event.url);
    if (!routePaths.includes(url.pathname)) return null;
    url.search = "";
    url.hash = "";
    return { ...event, url: url.href };
  } catch {
    return null;
  }
}

export function analyticsAllowed({
  production,
  origin,
  siteOrigin,
  doNotTrack,
  globalPrivacyControl,
}: {
  production: boolean;
  origin: string;
  siteOrigin?: string;
  doNotTrack?: string | null;
  globalPrivacyControl?: boolean;
}): boolean {
  if (
    !production ||
    !siteOrigin ||
    doNotTrack === "1" ||
    globalPrivacyControl === true
  )
    return false;
  try {
    return origin === new URL(siteOrigin).origin;
  } catch {
    return false;
  }
}

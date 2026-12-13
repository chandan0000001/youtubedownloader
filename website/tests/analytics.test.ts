import { test } from "node:test";
import assert from "node:assert/strict";
import { analyticsAllowed, sanitizeAnalytics } from "../src/analytics.ts";
test("analytics strips query strings/fragments and drops unknown routes and custom events", () => {
  assert.deepEqual(
    sanitizeAnalytics({
      type: "pageview",
      url: "https://protubex.vercel.app/download?token=secret#private",
    }),
    { type: "pageview", url: "https://protubex.vercel.app/download" },
  );
  assert.equal(
    sanitizeAnalytics({
      type: "pageview",
      url: "https://protubex.vercel.app/private/user123",
    }),
    null,
  );
  assert.equal(
    sanitizeAnalytics({ type: "event", url: "https://protubex.vercel.app/" }),
    null,
  );
});
test("collection is production-only and respects Do Not Track and Global Privacy Control", () => {
  const base = {
    production: true,
    origin: "https://protubex.vercel.app",
    siteOrigin: "https://protubex.vercel.app",
  };
  assert.equal(analyticsAllowed(base), true);
  for (const options of [
    { production: false },
    { doNotTrack: "1" },
    { globalPrivacyControl: true },
    { origin: "http://localhost:4187" },
    { origin: "https://preview.vercel.app" },
    { siteOrigin: "invalid" },
  ])
    assert.equal(analyticsAllowed({ ...base, ...options }), false);
});

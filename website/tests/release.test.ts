import { test } from "node:test";
import assert from "node:assert/strict";
import {
  fallback,
  parseRelease,
  suggestedOS,
  fetchRelease,
} from "../src/release.ts";
const valid = () => ({
  ...structuredClone(fallback),
  tag_name: fallback.version,
  draft: false,
  prerelease: false,
});
test("accepts complete published versioned release and bounds remote text", () => {
  const input = valid();
  input.body = "<script>alert(1)</script>" + "x".repeat(14000);
  const r = parseRelease(input);
  assert.equal(r.version, "v0.1.10");
  assert.equal(r.assets.length, 4);
  assert.equal(r.body.length, 12000);
});
test("rejects prerelease, draft, rolling tags, invalid dates and incomplete assets", () => {
  for (const patch of [
    { draft: true },
    { prerelease: true },
    { tag_name: "latest" },
    { published_at: "invalid" },
    { assets: valid().assets.slice(1) },
    { assets: [] },
  ])
    assert.throws(() => parseRelease({ ...valid(), ...patch }));
  for (const input of [null, "wrong", 22, {}])
    assert.throws(() => parseRelease(input));
});
test("rejects unsafe asset destinations, duplicate names and nonpositive sizes", () => {
  for (const patch of [
    { browser_download_url: "javascript:alert(1)" },
    { browser_download_url: "https://evil.example/protube-linux-x86_64" },
    { size: 0 },
    { name: "../protube-linux-x86_64" },
  ]) {
    const r = valid();
    Object.assign(r.assets[0], patch);
    assert.throws(() => parseRelease(r));
  }
  const r = valid();
  r.assets[0] = r.assets[1];
  assert.throws(() => parseRelease(r));
});
test("constructs canonical release URL instead of trusting remote html_url", () => {
  assert.equal(
    parseRelease({ ...valid(), html_url: "javascript:alert(1)" }).html_url,
    fallback.html_url,
  );
});
test("suggests desktop OS without treating mobile devices as binary targets", () => {
  assert.equal(suggestedOS("Mozilla Windows NT 10.0; Win64"), "windows");
  assert.equal(suggestedOS("Macintosh; Intel Mac OS X"), "macos");
  assert.equal(suggestedOS("X11; Linux x86_64"), "linux");
  for (const ua of [
    "Linux; Android 15",
    "iPhone; CPU iPhone OS like Mac OS X",
    "iPad; CPU OS like Mac OS X",
    "unknown",
  ])
    assert.equal(suggestedOS(ua), "");
});
test("handles network failure and HTTP rate limit without accepting invalid data", async (t) => {
  t.mock.method(
    globalThis,
    "fetch",
    async () => new Response("limited", { status: 403 }),
  );
  await assert.rejects(fetchRelease());
  t.mock.method(globalThis, "fetch", async () => {
    throw new TypeError("offline");
  });
  await assert.rejects(fetchRelease());
});

test("uses highest complete versioned release, ignoring rolling latest", async (t) => {
  t.mock.method(
    globalThis,
    "fetch",
    async () =>
      new Response(
        JSON.stringify([{ ...valid(), tag_name: "latest" }, valid()]),
        { status: 200 },
      ),
  );
  assert.equal((await fetchRelease()).version, "v0.1.10");
});

import { test } from "node:test";
import assert from "node:assert/strict";
import {
  mkdtempSync,
  mkdirSync,
  readFileSync,
  writeFileSync,
  rmSync,
  existsSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { generateMetadata } from "../scripts/generate-meta.mjs";
function fixture(run) {
  const dir = mkdtempSync(join(tmpdir(), "protube-website-meta-"));
  mkdirSync(join(dir, "dist"));
  writeFileSync(
    join(dir, "dist/index.html"),
    readFileSync(new URL("../index.html", import.meta.url)),
  );
  try {
    run(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}
function generate(dir, origin) {
  generateMetadata(origin, join(dir, "dist"));
}
test("unconfigured previews remain noindex and do not invent a deployment domain", () =>
  fixture((dir) => {
    generate(dir);
    assert.match(
      readFileSync(join(dir, "dist/robots.txt"), "utf8"),
      /Disallow: \//,
    );
    assert.match(
      readFileSync(join(dir, "dist/index.html"), "utf8"),
      /noindex,nofollow/,
    );
    assert.equal(existsSync(join(dir, "dist/sitemap.xml")), false);
  }));
test("approved-origin builds produce 22 sitemap entries and absolute social image", () =>
  fixture((dir) => {
    generate(dir, "https://protube.example");
    const sitemap = readFileSync(join(dir, "dist/sitemap.xml"), "utf8");
    assert.equal((sitemap.match(/<url>/g) || []).length, 22);
    assert.match(sitemap, /https:\/\/protube.example\/support/);
    assert.match(sitemap, /https:\/\/protube.example\/docs\/lifecycle/);
    assert.match(sitemap, /https:\/\/protube.example\/docs\/instagram/);
    assert.match(sitemap, /https:\/\/protube.example\/download\/windows/);
    assert.match(
      readFileSync(join(dir, "dist/robots.txt"), "utf8"),
      /Sitemap: https:\/\/protube.example\/sitemap.xml/,
    );
    const html = readFileSync(join(dir, "dist/index.html"), "utf8");
    assert.match(html, /content="index,follow"/);
    assert.match(html, /https:\/\/protube.example\/social-card.png/);
  }));
test("rejects insecure, credentialed and subpath deployment origins", () => {
  for (const origin of [
    "http://protube.example",
    "https://user:secret@protube.example",
    "https://protube.example/subpath",
    "https://protube.example/?x=1",
    "not a URL",
  ])
    fixture((dir) => assert.throws(() => generate(dir, origin)));
});

test("discovery files are honest Markdown and conformant ARD JSON, not SPA HTML", async () => {
  const { ConformanceTester } =
    await import("../node_modules/lighthouse/third-party/ard/ard.js");
  const llms = readFileSync(
    new URL("../public/llms.txt", import.meta.url),
    "utf8",
  );
  assert.match(llms, /^# ProTube\n/);
  assert.match(llms, /^> /m);
  assert.match(llms, /\[[^\]]+\]\([^)]+\)/);
  assert.doesNotMatch(llms, /<!doctype html>/i);
  const source = readFileSync(
    new URL("../public/.well-known/ard.json", import.meta.url),
    "utf8",
  );
  const manifest = JSON.parse(source);
  assert.deepEqual(manifest.entries, []);
  const tester = new ConformanceTester();
  assert.equal(
    tester.validate_manifest(
      source,
      "https://protubex.vercel.app/.well-known/ard.json",
    ),
    true,
  );
  assert.deepEqual(tester.errors, []);
  assert.deepEqual(tester.warnings, []);
  const config = JSON.parse(
    readFileSync(new URL("../vercel.json", import.meta.url), "utf8"),
  );
  const rewrite = new RegExp("^" + config.rewrites.at(-1).source + "$");
  for (const path of [
    "/llms.txt",
    "/.well-known/ard.json",
    "/docs/installation.md",
  ])
    assert.equal(rewrite.test(path), false);
  assert.equal(rewrite.test("/docs/installation"), true);
  assert.ok(
    config.rewrites.some(
      (rule) =>
        rule.source === "/download/windows" &&
        rule.destination === "/download/windows/index.html",
    ),
  );
});
test("only production deployments automatically use the approved public domain", async () => {
  const { resolveSiteOrigin } = await import("../scripts/site-config.mjs");
  assert.equal(resolveSiteOrigin({}), undefined);
  assert.equal(
    resolveSiteOrigin({ VERCEL_ENV: "production" }),
    "https://protubex.vercel.app",
  );
  assert.equal(
    resolveSiteOrigin({
      VERCEL_ENV: "preview",
      VITE_SITE_URL: "https://protubex.vercel.app",
    }),
    undefined,
  );
});

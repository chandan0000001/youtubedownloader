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
test("approved-origin builds produce 20 sitemap entries and absolute social image", () =>
  fixture((dir) => {
    generate(dir, "https://protube.example");
    const sitemap = readFileSync(join(dir, "dist/sitemap.xml"), "utf8");
    assert.equal((sitemap.match(/<url>/g) || []).length, 20);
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

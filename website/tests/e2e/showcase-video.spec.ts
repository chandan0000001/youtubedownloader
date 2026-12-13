import { test, expect } from "@playwright/test";
import { fallback } from "../../src/release";
import { showcaseMedia } from "../../src/showcase-media";
import { readFile } from "node:fs/promises";

// Normal regressions use decoded HLS fixtures, without external services.
// PROTUBE_LIVE_MUX=1 runs playback checks against the owner's upload.
const fixtureManifest = await readFile(
  new URL("../fixtures/hls/fixture.m3u8", import.meta.url),
  "utf8",
);
const liveMux = process.env.PROTUBE_LIVE_MUX === "1";
test.beforeEach(async ({ page }) => {
  if (!liveMux) {
    await page.route("https://**.mux.com/**", async (route) => {
      const url = new URL(route.request().url());
      const name = url.pathname.endsWith(".bin")
        ? url.pathname.split("/").pop()!
        : "fixture.m3u8";
      if (
        name !== "fixture.m3u8" &&
        !/^segment(?:[01][0-9]|2[0-3])\.bin$/.test(name)
      ) {
        await route.abort();
        return;
      }
      await route.fulfill({
        body:
          name === "fixture.m3u8"
            ? (() => {
                // A bounded 48-second playlist exercises the 20-second preview
                // window; discontinuities correctly reset repeated fixture PTS.
                // Unique request names distinguish late playlist entries from
                // actual requests for the opening, despite reusing fixture bytes.
                const split = fixtureManifest.indexOf("#EXTINF");
                const header = fixtureManifest.slice(0, split);
                const entries = fixtureManifest
                  .slice(split)
                  .replace("#EXT-X-ENDLIST", "")
                  .trim();
                return (
                  header +
                  [0, 1, 2]
                    .map((cycle) =>
                      entries.replace(
                        /segment0([0-7])\.bin/g,
                        (_, index) =>
                          `segment${String(cycle * 8 + Number(index)).padStart(2, "0")}.bin`,
                      ),
                    )
                    .join("\n#EXT-X-DISCONTINUITY\n") +
                  "\n#EXT-X-ENDLIST\n"
                );
              })()
            : await readFile(
                new URL(
                  `../fixtures/hls/segment${String(Number(name.match(/\d+/)?.[0]) % 8).padStart(2, "0")}.bin`,
                  import.meta.url,
                ),
              ),
        contentType: name.endsWith("m3u8")
          ? "application/vnd.apple.mpegurl"
          : "video/mp2t",
        headers: { "Access-Control-Allow-Origin": "*" },
      });
    });
  }
  await page.route("https://api.github.com/**", (route) =>
    route.fulfill({ json: [{ ...fallback, tag_name: fallback.version }] }),
  );
});
test("showcase loads on view, plays muted, pauses offscreen and resumes", async ({
  page,
}) => {
  test.setTimeout(30000);
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const mediaRequests: string[] = [];
  const errors: string[] = [];
  const playbackChunks: string[] = [];
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });
  page.on("request", (request) => {
    if (/\/assets\/hls-/.test(request.url()))
      playbackChunks.push(request.url());
    if (new URL(request.url()).hostname.endsWith(".mux.com"))
      mediaRequests.push(request.url());
  });
  await page.goto("/");
  const video = page.locator(".showcase-player video");
  await expect(video).not.toHaveAttribute("src");
  expect(mediaRequests).toEqual([]);
  expect(playbackChunks).toEqual([]);
  await video.scrollIntoViewIfNeeded();
  await expect
    .poll(
      () =>
        video.evaluate(
          (element: HTMLVideoElement) =>
            !element.paused && element.currentTime > 0,
        ),
      { timeout: 15000 },
    )
    .toBeTruthy();
  await expect
    .poll(() =>
      video.evaluate((element: HTMLVideoElement) => element.currentTime),
    )
    .toBeGreaterThanOrEqual(showcaseMedia.startAt);
  if (!liveMux)
    expect(
      mediaRequests.some((url) => /segment0[0-4]\.bin/.test(url)),
    ).toBeFalsy();
  await expect(video).toHaveJSProperty("muted", true);
  await expect(video).toHaveJSProperty("controls", false);
  await expect(page.locator(".showcase-section button")).toHaveCount(0);
  await expect(video).toHaveJSProperty("playsInline", true);
  expect(mediaRequests).toContain(showcaseMedia.stream);
  await expect
    .poll(() =>
      video.evaluate((element: HTMLVideoElement) => element.videoWidth),
    )
    .toBeGreaterThan(300);
  await expect(video).toHaveAttribute(
    "src",
    /^(blob:|https:\/\/stream\.mux\.com\/)/,
  );
  await expect(page.locator(".showcase-player")).not.toHaveAttribute(
    "tabindex",
  );
  await expect(page.locator(".showcase-player iframe")).toHaveCount(0);
  if (liveMux) {
    await expect
      .poll(() =>
        video.evaluate((element: HTMLVideoElement) => element.duration),
      )
      .toBeGreaterThan(119);
    await expect
      .poll(() =>
        video.evaluate((element: HTMLVideoElement) => element.duration),
      )
      .toBeLessThan(121);
    await page
      .locator(".showcase-section")
      .screenshot({ path: `qa/mux-${page.viewportSize()!.width}.png` });
  }
  await page.locator(".showcase-player").click();
  await expect(video).toHaveJSProperty("paused", false);
  const position = await video.evaluate(
    (element: HTMLVideoElement) => element.currentTime,
  );
  await page.evaluate(() => window.scrollTo(0, 0));
  await expect(video).toHaveJSProperty("paused", true);
  await video.scrollIntoViewIfNeeded();
  await expect
    .poll(() =>
      video.evaluate(
        (element: HTMLVideoElement, previousPosition: number) =>
          !element.paused && element.currentTime >= previousPosition,
        position,
      ),
    )
    .toBeTruthy();
  expect(errors).toEqual([]);
  // Controlled visibility event exercises hidden-tab handling without platform-dependent headless tab behavior.
  await page.evaluate(() => {
    Object.defineProperty(document, "hidden", {
      configurable: true,
      get: () => true,
    });
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await expect(video).toHaveJSProperty("paused", true);
  await page.evaluate(() => {
    Reflect.deleteProperty(document, "hidden");
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await expect
    .poll(() => video.evaluate((element: HTMLVideoElement) => !element.paused))
    .toBeTruthy();
});
test("reduced motion and save-data stay static and video clicks do nothing", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "connection", {
      configurable: true,
      value: { saveData: true },
    });
  });
  await page.goto("/");
  const video = page.locator(".showcase-player video");
  await video.scrollIntoViewIfNeeded();
  await page.locator(".showcase-player").click();
  await expect(video).not.toHaveAttribute("src");
  await expect(video).toHaveJSProperty("paused", true);
  await expect(page.locator(".showcase-loading img")).toHaveAttribute(
    "src",
    showcaseMedia.loadingStill,
  );
  await expect(page.locator(".showcase-player")).not.toHaveAttribute(
    "role",
    "button",
  );
});
test("blocked autoplay leaves a noninteractive poster without player chrome", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.addInitScript(() => {
    HTMLMediaElement.prototype.play = async () => {
      throw new DOMException("Autoplay blocked", "NotAllowedError");
    };
  });
  await page.goto("/");
  const video = page.locator(".showcase-player video");
  await video.scrollIntoViewIfNeeded();
  await expect(page.locator("#showcase-playback-help")).toContainText(
    "blocked by your browser",
  );
  await page.locator(".showcase-player").click();
  await expect(video).toHaveJSProperty("paused", true);
  await expect(video).toHaveJSProperty("controls", false);
  await expect(page.locator(".showcase-section button")).toHaveCount(0);
});

test("unavailable stream fails safely without controls or local video fallback", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.route("https://**.mux.com/**", (route) =>
    route.fulfill({
      status: 404,
      body: "Not found",
      headers: { "Access-Control-Allow-Origin": "*" },
    }),
  );
  await page.goto("/");
  const video = page.locator(".showcase-player video");
  await video.scrollIntoViewIfNeeded();
  await expect(page.locator("#showcase-playback-help")).toContainText(
    "could not load",
    { timeout: 15000 },
  );
  await expect(video).toHaveJSProperty("paused", true);
  await expect(video).toHaveJSProperty("controls", false);
  await expect(page.locator(".showcase-section button")).toHaveCount(0);
});

test("leaving the homepage destroys playback and viewport observers", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.goto("/");
  const video = page.locator(".showcase-player video");
  await video.scrollIntoViewIfNeeded();
  await expect
    .poll(
      () =>
        video.evaluate(
          (element: HTMLVideoElement) =>
            !element.paused && element.currentTime > 0,
        ),
      { timeout: 15000 },
    )
    .toBeTruthy();
  const element = await video.elementHandle();
  // Navigate through React Router to exercise effect cleanup without unloading the document.
  await page.evaluate(() => {
    document
      .querySelector<HTMLAnchorElement>('header a[href="/download"]')
      ?.click();
  });
  await expect(page).toHaveURL(/download$/);
  expect(
    await element!.evaluate((video: HTMLVideoElement) => ({
      paused: video.paused,
      source: video.getAttribute("src"),
    })),
  ).toEqual({ paused: true, source: null });
});

test("showcase prepares a small buffer nearby without playing or loading on initial view", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.goto("/");
  await page.evaluate(() => document.fonts.ready);
  const video = page.locator(".showcase-player video");
  await expect(video).not.toHaveAttribute("src");
  await page.evaluate(() => {
    const video = document.querySelector(".showcase-player video")!;
    const distance = video.getBoundingClientRect().top - innerHeight;
    window.scrollTo(0, Math.max(1, scrollY + distance - 30));
  });
  await expect
    .poll(
      () => video.evaluate((element: HTMLVideoElement) => element.readyState),
      { timeout: 15000 },
    )
    .toBeGreaterThanOrEqual(2);
  expect(
    await video.evaluate(
      (element: HTMLVideoElement) => element.getBoundingClientRect().top,
    ),
  ).toBeGreaterThan(await page.evaluate(() => innerHeight));
  await expect(video).toHaveJSProperty("paused", true);
  await expect
    .poll(() =>
      video.evaluate((element: HTMLVideoElement) => element.currentTime),
    )
    .toBeGreaterThanOrEqual(showcaseMedia.startAt);
  await video.scrollIntoViewIfNeeded();
  const start = Date.now();
  await expect
    .poll(
      () =>
        video.evaluate(
          (element: HTMLVideoElement) =>
            !element.paused && element.currentTime > 0,
        ),
      { timeout: 1500 },
    )
    .toBeTruthy();
  if (liveMux)
    console.log(
      `Mux prepared-start latency (${page.viewportSize()!.width}px): ${Date.now() - start}ms`,
    );
});

test("lazy loading keeps a real poster visible until playback begins", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  let release!: () => void;
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route(showcaseMedia.stream, async (route) => {
    await gate;
    await route.fallback();
  });
  const animationRequests: string[] = [];
  page.on("request", (request) => {
    if (request.url().endsWith(showcaseMedia.loadingGif))
      animationRequests.push(request.url());
  });
  try {
    await page.goto("/");
    const player = page.locator(".showcase-player");
    const video = player.locator("video");
    const loader = player.locator(".showcase-loading");
    const image = loader.locator("img");
    expect(animationRequests).toEqual([]);
    await expect(video).not.toHaveAttribute("src");
    await expect(image).toHaveAttribute("loading", "lazy");
    await expect(image).toHaveAttribute("src", showcaseMedia.loadingStill);
    await video.scrollIntoViewIfNeeded();
    await expect(player).toHaveAttribute("data-ready", "false");
    await expect(loader).toBeVisible();
    await expect(image).toHaveAttribute("src", showcaseMedia.loadingStill);
    await expect
      .poll(() =>
        image.evaluate(
          (element: HTMLImageElement) =>
            element.complete && element.naturalWidth > 0,
        ),
      )
      .toBeTruthy();
    expect(
      await image.evaluate((element: HTMLImageElement) => element.currentSrc),
    ).toContain(showcaseMedia.loadingStill);
    const before = await player.boundingBox();
    await page.evaluate(() => window.scrollTo(0, 0));
    await expect(image).toHaveAttribute("src", showcaseMedia.loadingStill);
    await video.scrollIntoViewIfNeeded();
    await expect(image).toHaveAttribute("src", showcaseMedia.loadingStill);
    await page.addStyleTag({
      content: "header, .skip-link { visibility: hidden !important; }",
    });
    await player.screenshot({
      path: `qa/loading-placeholder-${page.viewportSize()!.width}.png`,
    });
    release();
    await expect(player).toHaveAttribute("data-ready", "true", {
      timeout: 15000,
    });
    await expect(loader).toBeHidden();
    await expect(image).toHaveAttribute("src", showcaseMedia.loadingStill);
    await expect
      .poll(() =>
        video.evaluate(
          (element: HTMLVideoElement) =>
            !element.paused && element.currentTime > 0,
        ),
      )
      .toBeTruthy();
    const after = await player.boundingBox();
    expect(after!.width).toBe(before!.width);
    expect(after!.height).toBe(before!.height);
    await expect(video).toHaveJSProperty("controls", false);
    await expect(player.getByRole("button")).toHaveCount(0);
  } finally {
    release();
  }
});

test("preview loops back to its highlight instead of replaying the opening", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.goto("/");
  const video = page.locator(".showcase-player video");
  await video.scrollIntoViewIfNeeded();
  await expect
    .poll(
      () =>
        video.evaluate(
          (element: HTMLVideoElement) =>
            !element.paused && element.currentTime >= 18,
        ),
      { timeout: 15000 },
    )
    .toBeTruthy();
  await expect(video).toHaveJSProperty("loop", false);
  await video.evaluate((element: HTMLVideoElement) => {
    element.currentTime = element.duration - 0.12;
  });
  await expect
    .poll(
      () =>
        video.evaluate(
          (element: HTMLVideoElement) =>
            !element.paused &&
            element.currentTime >= 18 &&
            element.currentTime < 20,
        ),
      { timeout: 10000 },
    )
    .toBeTruthy();
});

test("homepage highlight loops at twenty seconds and full recording remains separate", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.goto("/");
  const video = page.locator(".showcase-player video");
  await video.scrollIntoViewIfNeeded();
  await expect
    .poll(() =>
      video.evaluate(
        (el: HTMLVideoElement) => !el.paused && el.currentTime >= 18,
      ),
    )
    .toBeTruthy();
  await video.evaluate((el: HTMLVideoElement) => {
    el.currentTime = 37.9;
  });
  await expect
    .poll(() =>
      video.evaluate(
        (el: HTMLVideoElement) => el.currentTime >= 18 && el.currentTime < 20,
      ),
    )
    .toBeTruthy();
  await page
    .getByRole("link", { name: "Watch the full walkthrough", exact: false })
    .click();
  await expect(page).toHaveURL(/\/showcase$/);
  await page.locator(".showcase-player video").scrollIntoViewIfNeeded();
  await expect
    .poll(() =>
      page
        .locator(".showcase-player video")
        .evaluate((el: HTMLVideoElement) => !el.paused),
    )
    .toBeTruthy();
  await page
    .locator(".showcase-player video")
    .evaluate((el: HTMLVideoElement) => {
      el.currentTime = 37.9;
    });
  await expect
    .poll(() =>
      page
        .locator(".showcase-player video")
        .evaluate((el: HTMLVideoElement) => el.currentTime > 38.1),
    )
    .toBeTruthy();
});

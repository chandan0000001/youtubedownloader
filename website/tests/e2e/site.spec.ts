import { test, expect } from "@playwright/test";
import { routePaths } from "../../src/config";
import { fallback } from "../../src/release";
import { isIndiaDaytime } from "../../src/theme-schedule";
const release = { ...fallback, tag_name: fallback.version };
test.beforeEach(async ({ page }) => {
  await page.route("https://api.github.com/**", (r) =>
    r.fulfill({ json: [release] }),
  );
});
test("every route renders with a heading, unique title, working local links and no overflow", async ({
  page,
}) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => {
    if (m.type() === "error") errors.push(m.text());
  });
  const titles = new Set<string>();
  for (const route of routePaths) {
    await page.goto(route);
    await expect(page.locator("main h1")).toBeVisible();
    await expect
      .poll(() => page.title())
      .not.toBe("ProTube — Your media. Your machine. Your control.");
    const title = await page.title();
    expect(titles.has(title), route + " duplicate title").toBeFalsy();
    titles.add(title);
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= innerWidth + 1,
      ),
      route + " overflow",
    ).toBeTruthy();
    for (const href of await page
      .locator('a[href^="/"]')
      .evaluateAll((links) => links.map((a) => a.getAttribute("href"))))
      expect(routePaths).toContain(href);
  }
  expect(errors).toEqual([]);
  await page.goto("/a-missing-page");
  await expect(
    page.getByRole("heading", { name: "This path ends here." }),
  ).toBeVisible();
});
test("copy buttons copy the displayed command with inline confirmation", async ({
  page,
}) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        writeText: async (text: string) => {
          (window as unknown as { copied: string }).copied = text;
        },
      },
    });
  });
  let count = 0;
  for (const path of [
    "/",
    "/download/linux",
    "/download/windows",
    "/download/macos",
    "/docs/installation",
    "/docs/cli",
    "/docs/browser",
    "/docs/lan",
    "/docs/configuration",
    "/docs/troubleshooting",
    "/docs/uninstall",
    "/contact",
  ]) {
    await page.goto(path);
    await expect(page.locator("main h1")).toBeVisible();
    for (const details of await page.locator("details").all())
      await details.evaluate((el) => el.setAttribute("open", ""));
    for (const command of await page.locator(".command").all()) {
      const text = await command.locator("pre").innerText();
      expect(
        text,
        "Commands must contain real newlines, never literal backslash-n sequences",
      ).not.toContain("\\n");
      expect(
        text,
        "PowerShell relative paths must contain one backslash",
      ).not.toContain(".\\\\");
      await command.getByRole("button").click();
      await expect(command.getByText("Copied", { exact: true })).toBeVisible();
      expect(
        await page.evaluate(
          () => (window as unknown as { copied: string }).copied,
        ),
      ).toBe(text);
      count++;
    }
  }
  expect(count).toBeGreaterThan(20);
});
test("manual platform selection, distro tabs and macOS boundaries", async ({
  page,
  isMobile,
}) => {
  await page.goto("/download");
  await page
    .getByRole("link", { name: "Windows installation", exact: true })
    .click();
  await expect(page.locator("main h1")).toContainText("Windows");
  await expect(
    page.locator(".command pre").filter({ hasText: "protube setup" }),
  ).toHaveText("protube setup\nprotube setup --auto\nprotube setup --manual");
  await expect(page.locator(".command:visible").first()).toContainText(
    "-Version v0.1.8",
  );
  await page.goto("/download/linux");
  for (const [name, manager] of [
    ["Arch", "pacman"],
    ["Fedora", "dnf"],
    ["Ubuntu / Debian", "apt-get"],
    ["openSUSE", "zypper"],
  ]) {
    await page.getByRole("button", { name, exact: true }).click();
    await expect(page.locator(".distro-note")).toContainText(manager);
  }
  await page.goto("/download/macos");
  await expect(
    page.getByText("Source builds only", { exact: true }),
  ).toBeVisible();
  expect(
    await page
      .getByRole("link", { name: /macos.*(dmg|pkg)|download.*macos binary/i })
      .count(),
  ).toBe(0);
  if (isMobile) {
    await page.getByRole("button", { name: "Open navigation" }).click();
    await expect(
      page.getByRole("navigation", { name: "Main navigation" }),
    ).toBeVisible();
  }
});
test("release fallback, refresh, cached metadata and rejected malicious metadata", async ({
  page,
}) => {
  await page.unroute("https://api.github.com/**");
  await page.route("https://api.github.com/**", (r) =>
    r.fulfill({ status: 403, body: "rate limited" }),
  );
  await page.goto("/download");
  await expect(page.getByText(/snapshot.*GitHub unavailable/)).toBeVisible();
  await expect(page.locator(".asset-row")).toHaveCount(4);
  await page.locator(".published-notes summary").click();
  await expect(page.locator(".release-notes h3")).toHaveText("What's New");
  await page.locator(".published-notes summary").click();
  await page.unroute("https://api.github.com/**");
  await page.route("https://api.github.com/**", (r) =>
    r.fulfill({ json: [release] }),
  );
  await page
    .getByRole("button", { name: "Refresh release information" })
    .click();
  await expect(page.getByText("Published on GitHub")).toBeVisible();
  await page.reload();
  await expect(page.getByText(/Cached GitHub release/)).toBeVisible();
  await page.evaluate(() => localStorage.removeItem("protube-release"));
  await page.unroute("https://api.github.com/**");
  await page.route("https://api.github.com/**", (r) =>
    r.fulfill({
      json: [{ ...release, tag_name: "<img src=x onerror=alert(1)>" }],
    }),
  );
  await page.reload();
  await expect(page.getByText(/snapshot.*GitHub unavailable/)).toBeVisible();
  await expect(page.locator("main img")).toHaveCount(0);
});
test("docs search, contents links, previous and next, contact and theme", async ({
  page,
}) => {
  await page.clock.install({ time: new Date("2026-01-01T06:00:00Z") });
  await page.goto("/docs");
  await page
    .getByRole("textbox", { name: "Search documentation" })
    .fill("PATH");
  await expect(page.locator(".search-results")).toContainText(
    "matching guides",
  );
  await page
    .locator(".search-results")
    .getByRole("link", { name: "Troubleshooting" })
    .click();
  await expect(page.locator("main h1")).toHaveText("Troubleshooting");
  await page
    .getByRole("link", { name: "Windows PATH has not updated", exact: true })
    .click();
  expect(page.url()).toContain("#section-1");
  await page
    .locator(".article-pagination")
    .getByRole("link", { name: /Next.*Uninstall/ })
    .click();
  await expect(page.locator("main h1")).toHaveText("Safe uninstallation");
  await page.goto("/contact");
  await expect(
    page.getByRole("link", { name: /Contact the Developer/ }).first(),
  ).toHaveAttribute("href", "https://t.me/coder_chandan");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await page.getByRole("button", { name: "Switch to dark theme" }).click();
  await page.getByRole("button", { name: "Switch to light theme" }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
});

test("theme follows the GMT+5:30 day schedule and switches at 7 AM", async ({
  page,
}) => {
  await page.clock.install({ time: new Date("2026-01-01T01:29:00Z") });
  await page.goto("/");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  await page.clock.fastForward(61_000);
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
});
test("terminal simulation and reduced motion remain user controlled", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/");
  await page
    .locator(".terminal")
    .getByRole("button", { name: "Audio", exact: true })
    .click();
  await expect(page.locator(".terminal-output")).toContainText("MP3");
  await expect(
    page.getByRole("button", { name: "Play simulation" }),
  ).toHaveCount(0);
  await page.getByRole("button", { name: "Setup", exact: true }).click();
  await expect(page.locator(".terminal-output")).toContainText("yt-dlp");
  await page.getByRole("button", { name: "Update", exact: true }).click();
  await expect(page.locator(".terminal-output")).toContainText("asynchronous");
  await expect(page.locator(".terminal-controls")).toContainText("1/3");
});
test("keyboard skip link and command focus, no storage and offline fallback", async ({
  page,
}) => {
  await page.addInitScript(() => {
    Storage.prototype.getItem = () => {
      throw new Error("blocked");
    };
    Storage.prototype.setItem = () => {
      throw new Error("blocked");
    };
  });
  await page.unroute("https://api.github.com/**");
  await page.route("https://api.github.com/**", (r) => r.abort());
  await page.goto("/download/linux");
  await expect(page.getByText(/snapshot.*GitHub unavailable/)).toBeVisible();
  await page.keyboard.press("Tab");
  await expect(
    page.getByRole("link", { name: "Skip to content" }),
  ).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/#main$/);
  await expect(page.locator("main")).toBeFocused();
  await page.locator(".command:visible pre").first().focus();
  await expect(page.locator(".command:visible pre").first()).toBeFocused();
});
test("capture visual QA pages", async ({ page }, info) => {
  for (const [path, name] of [
    ["/", "home"],
    ["/download", "download"],
    ["/download/windows", "windows"],
    ["/docs/installation", "docs"],
    ["/security", "security"],
  ]) {
    await page.goto(path);
    await expect(page.locator("main h1")).toBeVisible();
    await page.evaluate(() => document.fonts.ready);
    await page.screenshot({
      path: `qa/${name}-${info.project.name}.png`,
      fullPage: true,
      animations: "disabled",
    });
  }
});
test("OS suggestion, clipboard failure and bounded API timeout", async ({
  page,
}) => {
  await page.goto("/download");
  const ua = await page.evaluate(() => navigator.userAgent);
  const expected = /windows/i.test(ua)
    ? "Windows"
    : /macintosh|mac os/i.test(ua) && !/iphone|ipad/i.test(ua)
      ? "macOS"
      : /linux/i.test(ua) && !/android/i.test(ua)
        ? "Linux"
        : "";
  if (expected)
    await expect(page.locator(".platform-card.suggested")).toContainText(
      expected,
    );
  else await expect(page.locator(".platform-card.suggested")).toHaveCount(0);
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", {
      value: {
        writeText: async () => {
          throw new Error("permission denied");
        },
      },
    });
  });
  await page.goto("/download/linux");
  await page.locator(".command:visible").first().getByRole("button").click();
  await expect(page.getByText("Select the command to copy")).toBeVisible();
  await page.evaluate(() => localStorage.removeItem("protube-release"));
  await page.unroute("https://api.github.com/**");
  await page.route("https://api.github.com/**", async () => {
    /* Intentionally no response; client must time out. */
  });
  await page.reload();
  await expect(page.getByText(/snapshot.*GitHub unavailable/)).toBeVisible({
    timeout: 9000,
  });
});
test("light theme, narrow desktop scaling and security headers", async ({
  page,
}) => {
  const response = await page.goto("/");
  expect(response?.headers()["content-security-policy"]).toContain(
    "script-src 'self'",
  );
  const startsLight = isIndiaDaytime();
  await expect(page.locator("html")).toHaveAttribute(
    "data-theme",
    startsLight ? "light" : "dark",
  );
  await page
    .getByRole("button", {
      name: startsLight ? "Switch to dark theme" : "Switch to light theme",
    })
    .click();
  await page
    .getByRole("button", {
      name: startsLight ? "Switch to light theme" : "Switch to dark theme",
    })
    .click();
  await page.setViewportSize({ width: 320, height: 740 });
  await expect(page.locator("main h1")).toBeVisible();
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth + 1,
    ),
  ).toBeTruthy();
  await page.screenshot({
    path: "test-results/light-narrow.png",
    fullPage: true,
    animations: "disabled",
  });
});

test("mobile navigation opens as a full-width two-column menu", async ({
  page,
}) => {
  await page.setViewportSize({ width: 360, height: 800 });
  await page.goto("/");
  await page.getByRole("button", { name: "Open navigation" }).click();

  const nav = page.getByRole("navigation", { name: "Main navigation" });
  await expect(nav).toBeVisible();
  const bounds = await nav.boundingBox();
  expect(bounds).not.toBeNull();
  expect(bounds!.x).toBeGreaterThanOrEqual(0);
  expect(bounds!.width).toBeGreaterThan(300);
  expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(360);
  await expect(nav.getByRole("link", { name: "Documentation" })).toBeVisible();

  const documentation = await nav
    .getByRole("link", { name: "Documentation" })
    .boundingBox();
  expect(documentation?.width).toBeGreaterThan(100);
});

test("documentation OS filters remain linked to their visible contents", async ({
  page,
}) => {
  await page.goto("/docs/installation");
  await page.getByRole("button", { name: "Windows", exact: true }).click();
  await expect(
    page.getByRole("heading", { name: "Install on Windows", exact: true }),
  ).toBeVisible();
  await expect(
    page.getByRole("heading", { name: "Install on Linux", exact: true }),
  ).toHaveCount(0);
  await page.getByRole("button", { name: "Linux", exact: true }).click();
  await expect(
    page.getByRole("heading", { name: "Install on Linux", exact: true }),
  ).toBeVisible();
  await expect(
    page.getByRole("heading", { name: "Install on Windows", exact: true }),
  ).toHaveCount(0);
  await page
    .getByRole("button", { name: "All platforms", exact: true })
    .click();
  await expect(
    page.getByRole("heading", { name: "Install on Windows", exact: true }),
  ).toBeVisible();
});

test("release notes use readable Markdown with safe links and no raw HTML", async ({
  page,
}, info) => {
  await page.unroute("https://api.github.com/**");
  const body =
    "Versioned release `v0.1.6`.\n\n**Version:** `v0.1.6`\n\n### What’s New\n- Hybrid Instagram engine with `protube setup`.\n- Dynamic port selection (`--port auto`) and port-scoped sessions.\n\n[Official release](https://github.com/chandan0000001/youtubedownloader/releases/tag/v0.1.6)\n\n<script>window.compromised=true</script>\n\n![Blocked image](https://evil.example/tracking.png)\n\n[Unsafe](javascript:alert(1))";
  await page.route("https://api.github.com/**", (r) =>
    r.fulfill({ json: [{ ...release, body }] }),
  );
  await page.goto("/download");
  await page.locator(".published-notes summary").click();
  const notes = page.locator(".release-notes");
  await expect(
    notes.getByRole("heading", { name: "What’s New" }),
  ).toBeVisible();
  await expect(notes.locator("li")).toHaveCount(2);
  await expect(notes.locator("strong")).toHaveText("Version:");
  await expect(notes.locator("code").first()).toHaveText("v0.1.6");
  await expect(
    notes.locator('script, img, a[href^="javascript:"]'),
  ).toHaveCount(0);
  expect(
    await notes.evaluate((el) => getComputedStyle(el).fontFamily),
  ).toContain("sans-serif");
  await expect(
    notes.getByRole("link", { name: "Official release" }),
  ).toHaveAttribute("rel", "noopener noreferrer");
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth + 1,
    ),
  ).toBeTruthy();
  await notes.screenshot({
    path: `qa/release-notes-${info.project.name}.png`,
    animations: "disabled",
  });
});

test("terminal advances automatically at 900ms with no playback controls", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.addInitScript(() => {
    const original = window.setInterval;
    window.setInterval = ((
      handler: TimerHandler,
      delay?: number,
      ...args: unknown[]
    ) => {
      if (delay === 900)
        (window as unknown as { terminalInterval: number }).terminalInterval =
          delay;
      return original(handler, delay, ...args);
    }) as typeof window.setInterval;
  });
  await page.goto("/");
  const output = page.locator(".terminal-output");
  await page.locator(".terminal").scrollIntoViewIfNeeded();
  await expect(output).toBeVisible();
  const first = await output.innerText();
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          (window as unknown as { terminalInterval: number }).terminalInterval,
      ),
    )
    .toBe(900);
  await expect
    .poll(() => output.innerText(), { timeout: 2200 })
    .not.toBe(first);
  await expect(page.locator(".terminal-controls button")).toHaveCount(0);
});

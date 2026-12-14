import { test, expect } from "@playwright/test";
import { fallback } from "../../src/release";

test.beforeEach(async ({ page }) => {
  await page.route("https://api.github.com/**", (route) =>
    route.fulfill({ json: [{ ...fallback, tag_name: fallback.version }] }),
  );
  await page.route("https://*.mux.com/**", (route) => route.abort());
});

test("engine examples remain local illustrations and expose the selected media format", async ({
  page,
}) => {
  await page.goto("/");
  const demo = page.getByRole("region", {
    name: "Illustrative download engine workflow",
  });
  await demo.scrollIntoViewIfNeeded();
  await expect(
    demo.getByText("No media is downloaded by this website.", { exact: false }),
  ).toBeVisible();
  await demo.getByRole("button", { name: "Audio", exact: true }).click();
  await expect(
    demo.getByRole("button", { name: "Audio", exact: true }),
  ).toHaveAttribute("aria-pressed", "true");
  await expect(demo.locator(".engine-file strong")).toHaveText("Track.mp3");
  await demo.getByRole("button", { name: "Playlist", exact: true }).click();
  await expect(demo.locator(".engine-input code")).toContainText(
    "playlist?list=",
  );
  await expect(demo.locator(".engine-file strong")).toHaveText(
    "Selected playlist items",
  );
  await expect(page.locator(".lifecycle-ledger")).toContainText(
    "protube --uninstall",
  );
});

test("reduced motion uses a complete static workflow and stays within a narrow viewport", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.setViewportSize({ width: 320, height: 740 });
  await page.goto("/");
  const demo = page.locator(".engine-demo");
  await demo.scrollIntoViewIfNeeded();
  await expect(demo.locator(".engine-detail-count")).toHaveText("04 / 04");
  await page.waitForTimeout(2000);
  await expect(demo.locator(".engine-detail-count")).toHaveText("04 / 04");
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth + 1,
    ),
  ).toBeTruthy();
  await page
    .getByRole("link", {
      name: "Explore the application lifecycle",
      exact: true,
    })
    .click();
  await expect(page.locator("main h1")).toContainText("Application lifecycle");
});

test("the engine sequence advances in view and stops when scrolled away", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.goto("/");
  const demo = page.locator(".engine-demo");
  await demo.scrollIntoViewIfNeeded();
  await expect(demo.locator(".engine-detail-count")).toHaveText("02 / 04", {
    timeout: 5000,
  });
  await page.evaluate(() => window.scrollTo(0, 0));
  await page.waitForTimeout(250);
  const stopped = await demo.locator(".engine-detail-count").textContent();
  await page.waitForTimeout(2100);
  await expect(demo.locator(".engine-detail-count")).toHaveText(stopped!);
});

test("homepage presents both interfaces together with working guide links", async ({
  page,
}) => {
  await page.goto("/");
  const workspace = page.getByRole("region", {
    name: "ProTube terminal and browser previews",
  });
  await expect(workspace.locator(".terminal")).toBeVisible();
  await expect(workspace.locator(".workspace-screen img")).toBeVisible();
  await expect(
    page.getByRole("group", { name: "Product interface preview" }),
  ).toHaveCount(0);
  await workspace
    .getByRole("link", { name: "Read the terminal guide" })
    .click();
  await expect(page).toHaveURL(/\/docs\/cli$/);
  await page.goto("/");
  await page
    .getByRole("link", { name: "Explore the browser studio", exact: true })
    .click();
  await expect(page).toHaveURL(/\/docs\/browser$/);
});

test("privacy comparison explains real boundaries without absolute security claims", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/");
  await expect(page.locator("h1")).toContainText("Built with Rust.");
  await expect(page.locator(".home-intro-action")).toContainText(
    "Your privacy matters.",
  );
  const comparison = page.getByRole("region", {
    name: "Illustrative download privacy comparison",
  });
  await comparison.scrollIntoViewIfNeeded();
  await expect(comparison).toHaveAttribute("data-stage", "2");
  await expect(comparison).toContainText("not how every site behaves");
  await expect(comparison).toContainText("No downloader is risk-free");
  await expect(comparison).toContainText(
    "Platform requests and external tools remain separate trust boundaries",
  );
  await expect(comparison.locator(".privacy-route-node")).toHaveCount(6);
  await expect(
    comparison.getByRole("img", { name: /third-party download path/ }),
  ).toBeVisible();
  await expect(comparison.locator(".privacy-threat-scene")).toContainText(
    "unexpected_payload.exe",
  );
  await expect(comparison.locator(".privacy-threat-scene")).toContainText(
    "Running untrusted code can compromise it",
  );
  await expect(comparison.locator(".local-download-scene")).toContainText(
    "Download and processing on this host",
  );
  await expect(comparison.locator(".local-download-scene")).toContainText(
    "~/Downloads/ProDownloader/",
  );
  await comparison
    .getByRole("link", { name: "See how protection works" })
    .click();
  await expect(page).toHaveURL(/\/security$/);
});

test("privacy motion advances only while its illustration is visible", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.goto("/");
  const comparison = page.locator(".privacy-flow");
  await comparison.scrollIntoViewIfNeeded();
  const initial = await comparison.getAttribute("data-stage");
  await expect
    .poll(() => comparison.getAttribute("data-stage"), { timeout: 4000 })
    .not.toBe(initial);
  await page.evaluate(() => window.scrollTo(0, 0));
  await page.waitForTimeout(300);
  const stopped = await comparison.getAttribute("data-stage");
  await page.waitForTimeout(1700);
  await expect(comparison).toHaveAttribute("data-stage", stopped!);
});

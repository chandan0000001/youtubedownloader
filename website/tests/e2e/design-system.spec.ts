import { test, expect } from "@playwright/test";
import { fallback } from "../../src/release";
test.beforeEach(async ({ page }) => {
  await page.route("https://api.github.com/**", (route) =>
    route.fulfill({ json: [{ ...fallback, tag_name: fallback.version }] }),
  );
});
test("Remotion installation artwork advances only while visible and has no transport controls", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.goto("/download");
  const scene = page.locator(".remotion-illustration [data-frame]");
  await expect(scene).toBeVisible();
  const first = Number(await scene.getAttribute("data-frame"));
  await expect
    .poll(async () => Number(await scene.getAttribute("data-frame")))
    .toBeGreaterThan(first);
  await expect(page.locator(".remotion-illustration button")).toHaveCount(0);
  await page.locator("footer").scrollIntoViewIfNeeded();
  await page.waitForTimeout(250);
  const paused = await scene.getAttribute("data-frame");
  await page.waitForTimeout(500);
  await expect(scene).toHaveAttribute("data-frame", paused!);
});
test("reduced motion skips the Remotion bundle and retains the complete diagram", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  const loaded: string[] = [];
  page.on("request", (request) => loaded.push(request.url()));
  await page.goto("/security");
  await expect(page.locator(".motion-static")).toBeVisible();
  await expect(page.locator(".remotion-illustration")).toHaveCount(0);
  expect(
    loaded.some((url) => url.includes("DistributionComposition")),
  ).toBeFalsy();
  for (const link of await page.locator(".article-index a[href^='#']").all()) {
    const target = await link.getAttribute("href");
    await expect(page.locator(target!)).toHaveCount(1);
  }
});
test("release archive anchors and complete footer guide navigation work", async ({
  page,
}) => {
  await page.goto("/changelog");
  await page
    .getByRole("navigation", { name: "Release versions" })
    .getByRole("link", { name: "v0.1.6", exact: true })
    .click();
  await expect(page).toHaveURL(/#release-0.1.6$/);
  await expect(page.locator('[id="release-0.1.6"]')).toBeInViewport();
  await page
    .locator(".footer-resources")
    .getByRole("link", { name: "Instagram authentication", exact: true })
    .click();
  await expect(page.locator("main h1")).toHaveText("Instagram authentication");
});

test("handbook navigation stays usable when collapsed on mobile", async ({
  page,
}) => {
  await page.goto("/docs");
  const toggle = page.getByRole("button", {
    name: "Browse guides",
    exact: true,
  });
  if (await toggle.isVisible()) {
    const search = page.getByRole("textbox", { name: "Search documentation" });
    await search.fill("PATH");
    await expect(toggle).toHaveCount(0);
    await search.fill("");
    await expect(toggle).toHaveAttribute("aria-expanded", "false");
    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-expanded", "true");
  }
  await page
    .getByRole("navigation", { name: "Documentation", exact: true })
    .getByRole("link", { name: "Instagram authentication", exact: true })
    .click();
  await expect(page.locator("main h1")).toHaveText("Instagram authentication");
});

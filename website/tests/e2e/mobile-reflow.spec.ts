import { test, expect } from "@playwright/test";
import { routePaths, installLinux } from "../../src/config";
import { fallback } from "../../src/release";

test("all mobile content reflows without inner horizontal scrolling", async ({
  page,
  isMobile,
}) => {
  test.skip(
    !isMobile,
    "Exercise the touch/mobile project at multiple viewport sizes.",
  );
  test.setTimeout(90000);
  await page.route("https://api.github.com/**", (route) =>
    route.fulfill({ json: [{ ...fallback, tag_name: fallback.version }] }),
  );
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", {
      value: {
        writeText: async (text: string) => {
          (window as unknown as { copied: string }).copied = text;
        },
      },
    });
  });
  for (const width of [320, 360, 390, 768]) {
    await page.setViewportSize({ width, height: 800 });
    for (const path of routePaths) {
      await page.goto(path);
      await expect(page.locator("main h1")).toBeVisible();
      await page.evaluate(() => document.fonts.ready);
      for (const details of await page.locator("main details").all())
        await details.evaluate((element) => element.setAttribute("open", ""));
      if (await page.locator(".published-notes").count())
        await expect(page.locator(".release-notes")).toBeVisible();
      const overflow = await page.evaluate(() =>
        Array.from(document.querySelectorAll("body *"))
          .filter(
            (element): element is HTMLElement => element instanceof HTMLElement,
          )
          .filter((element) => {
            const bounds = element.getBoundingClientRect();
            return (
              bounds.width > 20 &&
              bounds.height > 1 &&
              element.clientWidth > 0 &&
              element.scrollWidth > element.clientWidth + 1
            );
          })
          .map((element) => ({
            tag: element.tagName,
            class: element.className,
            width: element.clientWidth,
            content: element.scrollWidth,
          })),
      );
      expect(
        overflow,
        `${path} at ${width}px must fit, including expanded content`,
      ).toEqual([]);
      expect(
        await page.evaluate(
          () => document.documentElement.scrollWidth <= innerWidth + 1,
        ),
      ).toBeTruthy();
      if (path === "/download") {
        await expect(
          page.locator(".platform-support .table-mobile"),
        ).toBeVisible();
        await expect(
          page.locator(".requirements-panel .table-mobile"),
        ).toBeVisible();
        await expect(
          page
            .locator(".platform-support .table-mobile")
            .getByRole("heading", { name: "Linux x86_64", exact: true }),
        ).toBeVisible();
        await expect(
          page
            .locator(".requirements-panel .table-mobile")
            .getByRole("heading", { name: "Local yt-dlp-ejs", exact: true }),
        ).toBeVisible();
        for (const table of await page.locator(".table-desktop").all())
          await expect(table).toBeHidden();
        if (width === 360) {
          await page
            .locator(".platform-support")
            .screenshot({ path: "qa/mobile-platform-support-360.png" });
          await page
            .locator(".requirements-panel")
            .screenshot({ path: "qa/mobile-dependencies-360.png" });
          await page
            .locator(".integrity-guide")
            .screenshot({ path: "qa/mobile-checksum-360.png" });
        }
      }
      if (path === "/download/linux") {
        const installer = page
          .locator(".command")
          .filter({ has: page.locator("code", { hasText: "curl -fL" }) });
        await installer.getByRole("button").click();
        expect(
          await page.evaluate(
            () => (window as unknown as { copied: string }).copied,
          ),
        ).toBe(installLinux);
      }
    }
  }
});

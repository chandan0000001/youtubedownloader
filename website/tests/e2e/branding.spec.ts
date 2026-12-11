import { test, expect } from "@playwright/test";

test("custom favicon, Apple icon and manifest assets resolve as actual images", async ({
  page,
}) => {
  await page.goto("/");
  const icons = await page
    .locator('link[rel="icon"], link[rel="apple-touch-icon"]')
    .evaluateAll((links) =>
      links.map((link) => ({
        href: link.getAttribute("href")!,
        size: Number(link.getAttribute("sizes")!.split("x")[0]),
      })),
    );
  expect(icons.map((icon) => icon.size).sort((a, b) => a - b)).toEqual([
    16, 32, 64, 180,
  ]);
  for (const icon of icons) {
    const response = await page.request.get(icon.href);
    expect(response.status()).toBe(200);
    expect(response.headers()["content-type"]).toContain("image/png");
    const png = await response.body();
    expect(png.subarray(1, 4).toString()).toBe("PNG");
    expect(png.readUInt32BE(16)).toBe(icon.size);
    expect(png.readUInt32BE(20)).toBe(icon.size);
  }
  const ico = await page.request.get("/favicon.ico");
  expect(ico.status()).toBe(200);
  expect([...(await ico.body()).subarray(0, 4)]).toEqual([0, 0, 1, 0]);
  const manifestResponse = await page.request.get("/site.webmanifest");
  expect(manifestResponse.status()).toBe(200);
  const manifest = await manifestResponse.json();
  expect(manifest.short_name).toBe("ProTube");
  expect(manifest.display).toBe("browser");
  expect(manifest.icons.map((icon: { sizes: string }) => icon.sizes)).toEqual([
    "192x192",
    "512x512",
  ]);
  for (const icon of manifest.icons) {
    const response = await page.request.get(icon.src);
    expect(response.status()).toBe(200);
    expect(response.headers()["content-type"]).toContain("image/png");
  }
  await page.goto("/docs/installation");
  expect(
    await page.locator('link[rel="icon"][sizes="32x32"]').getAttribute("href"),
  ).toBe(icons.find((icon) => icon.size === 32)!.href);
});

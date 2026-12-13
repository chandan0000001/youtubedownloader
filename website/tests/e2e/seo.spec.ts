import { test, expect } from "@playwright/test";

test("agent discovery endpoints return their real formats, not SPA HTML", async ({
  request,
}) => {
  const llms = await request.get("/llms.txt");
  expect(llms.status()).toBe(200);
  expect(llms.headers()["content-type"]).toContain("text/plain");
  expect(await llms.text()).toMatch(/^# ProTube\n/);
  const manifest = await request.get("/.well-known/ard.json");
  expect(manifest.status()).toBe(200);
  expect(manifest.headers()["content-type"]).toContain("application/ard+json");
  expect((await manifest.json()).entries).toEqual([]);
  const markdown = await request.get("/docs/installation.md");
  expect(markdown.status()).toBe(200);
  expect(markdown.headers()["content-type"]).toContain("text/markdown");
  expect(await markdown.text()).toContain("# Installation & setup");
  const missing = await request.get("/.well-known/not-a-real-resource.json");
  expect(missing.status()).toBe(404);
});
test("routes remain readable without JavaScript and ship route-specific metadata", async ({
  browser,
  baseURL,
}) => {
  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();
  for (const [path, title] of [
    ["/download/windows", "ProTube for Windows."],
    ["/docs/installation", "Installation & setup"],
    ["/security", "Understand the boundaries."],
  ]) {
    const response = await page.goto(baseURL + path);
    await expect(page.locator("main h1")).toHaveText(title);
    expect(await response!.text()).not.toContain("Opening page…");
    await expect(page.locator('meta[name="description"]')).toHaveAttribute(
      "content",
      /.+/,
    );
    if (
      (await page.locator('meta[name="robots"]').getAttribute("content")) ===
      "index,follow"
    ) {
      await expect(page.locator('link[rel="canonical"]')).toHaveAttribute(
        "href",
        "https://protubex.vercel.app" + path,
      );
      await expect(page.locator('meta[property="og:url"]')).toHaveAttribute(
        "content",
        "https://protubex.vercel.app" + path,
      );
    }
  }
  await context.close();
});

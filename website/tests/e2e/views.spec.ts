import { test, expect } from "@playwright/test";
test.beforeEach(async ({ page }) => {
  await page.route("https://api.github.com/**", (route) => route.abort());
});
test("top badge shows real aggregate views and survives reload without a client-side increment", async ({
  page,
}) => {
  let reads = 0;
  await page.route("**/api/views", (route) => {
    reads++;
    return route.fulfill({ json: { total: 12345, status: "available" } });
  });
  await page.goto("/");
  const badge = page.locator(".total-views");
  await expect(badge).toContainText("12,345");
  await page.reload();
  await expect(badge).toContainText("12,345");
  expect(reads).toBe(2);
  await badge.click();
  await expect(page).toHaveURL(/\/privacy$/);
  await expect(page.locator("#website-views")).toContainText(
    "not unique people",
  );
});
test("unavailable, invalid and genuine-zero totals are distinguished", async ({
  page,
}) => {
  for (const [total, status, expected] of [
    [null, "unavailable", "—"],
    ["900", "available", "—"],
    [-3, "available", "—"],
    [0, "available", "0"],
    [123, "stale", "123"],
  ] as const) {
    await page.route("**/api/views", (route) =>
      route.fulfill({ json: { total, status } }),
    );
    await page.goto("/");
    await expect(page.locator(".total-views strong")).toHaveText(expected);
    await page.unroute("**/api/views");
  }
});
test("API failure does not block the page or fabricate a count", async ({
  page,
}) => {
  await page.route("**/api/views", (route) => route.abort());
  await page.goto("/");
  await expect(page.locator(".total-views strong")).toHaveText("—");
  await expect(page.locator("main h1")).toBeVisible();
  await expect(page.getByRole("link", { name: /Get ProTube/ })).toBeVisible();
});
test("local counter endpoint is JSON, read-only and outside SPA fallback", async ({
  request,
}) => {
  const response = await request.get("/api/views");
  expect(response.status()).toBe(200);
  expect(response.headers()["content-type"]).toContain("application/json");
  expect(await response.json()).toEqual({ total: null, status: "unavailable" });
  expect((await request.post("/api/views")).status()).toBe(405);
  expect((await request.get("/api/views?projectId=untrusted")).status()).toBe(
    400,
  );
});

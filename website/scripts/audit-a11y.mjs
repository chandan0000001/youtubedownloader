/* global document, window, localStorage, getComputedStyle */
import { chromium } from "@playwright/test";
import axeCore from "axe-core";
import { routePaths } from "../src/config.ts";
import { writeFileSync } from "node:fs";
const axe = axeCore.source;
const routes = routePaths;
const target = new URL(process.env.QA_BASE_URL || "http://127.0.0.1:4175");
if (!["127.0.0.1", "localhost", "[::1]"].includes(target.hostname))
  throw new Error("Audit only a controlled localhost preview.");
const browser = await chromium.launch();
const results = [];
for (const theme of ["dark", "light"]) {
  const page = await browser.newPage({
    viewport: { width: theme === "dark" ? 390 : 1440, height: 960 },
  });
  await page.addInitScript(
    (theme) => localStorage.setItem("protube-theme", theme),
    theme,
  );
  await page.route("https://api.github.com/**", (r) => r.abort());
  for (const route of routes) {
    await page.goto(new URL(route, target).href);
    await page.locator("main h1").waitFor();
    await page.evaluate(() => document.fonts.ready);
    await page.waitForFunction(
      () => getComputedStyle(document.querySelector("main")).opacity === "1",
    );
    await page.evaluate(axe);
    const audit = await page.evaluate(async () =>
      window.axe.run(document, {
        runOnly: {
          type: "tag",
          values: ["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"],
        },
      }),
    );
    results.push({
      route,
      theme,
      width: theme === "dark" ? 390 : 1440,
      violations: audit.violations,
      incomplete: audit.incomplete.map((a) => ({
        id: a.id,
        description: a.description,
      })),
    });
    if (audit.violations.length)
      console.log(
        theme,
        route,
        audit.violations.map((v) => v.id),
      );
  }
  await page.close();
}
writeFileSync(
  new URL("../qa/accessibility.json", import.meta.url),
  JSON.stringify(results, null, 2),
);
console.log(
  "Audited",
  results.length,
  "route/theme/viewport combinations;",
  results.reduce((n, r) => n + r.violations.length, 0),
  "violations.",
);
await browser.close();
if (results.some((r) => r.violations.length)) process.exitCode = 1;

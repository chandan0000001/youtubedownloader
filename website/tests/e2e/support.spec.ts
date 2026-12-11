import { test, expect } from "@playwright/test";
import { readFile } from "node:fs/promises";

const upi = "chandanx86@fam";
const solana = "AaBsnrCH31ScYcPbQnMtjy36eas2bjTheQDnPDzEWZq3";

test("donation details match both READMEs and copy without starting payment requests", async ({
  page,
}) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        writeText: async (value: string) => {
          (window as unknown as { copied: string }).copied = value;
        },
      },
    });
  });
  await page.goto("/contact");
  const support = page.locator("#support");
  await expect(
    support.getByRole("heading", { name: "Support ProTube." }),
  ).toBeVisible();
  await expect(support.locator("code")).toHaveText([upi, solana]);
  const qr = support.getByRole("img", { name: "UPI donation QR code" });
  await qr.scrollIntoViewIfNeeded();
  await expect
    .poll(() =>
      qr.evaluate(
        (image: HTMLImageElement) =>
          image.complete && image.naturalWidth === 362,
      ),
    )
    .toBeTruthy();
  expect((await qr.getAttribute("src"))!).toMatch(
    /^\/images\/support-upi-[a-f0-9]+\.png$/,
  );
  for (const [label, value] of [
    ["UPI ID", upi],
    ["Solana address", solana],
  ]) {
    const copy = support.getByRole("button", { name: `Copy ${label}` });
    await copy.click();
    await expect(copy).toContainText("Copied");
    expect(
      await page.evaluate(
        () => (window as unknown as { copied: string }).copied,
      ),
    ).toBe(value);
  }
  for (const relative of ["../../../README.md", "../../README.md"]) {
    const readme = await readFile(new URL(relative, import.meta.url), "utf8");
    expect(readme).toContain(upi);
    expect(readme).toContain(solana);
    expect(readme).not.toContain("`chandan86@fam`");
    expect(readme).toContain((await qr.getAttribute("src"))!.split("/").pop()!);
  }
  await page.addStyleTag({
    content: "header, .skip-link { visibility: hidden !important; }",
  });
  await support.screenshot({
    path: `qa/support-${page.viewportSize()!.width}.png`,
  });
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth + 1,
    ),
  ).toBeTruthy();
  await expect(
    page.locator("footer").getByRole("link", { name: "Support ProTube" }),
  ).toHaveAttribute("href", "/contact");
});

test("payment address remains selectable when clipboard access is denied", async ({
  page,
}) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        writeText: async () => {
          throw new DOMException("Denied", "NotAllowedError");
        },
      },
    });
  });
  await page.goto("/contact");
  const support = page.locator("#support");
  await support.getByRole("button", { name: "Copy Solana address" }).click();
  await expect(
    support.getByRole("button", { name: "Copy Solana address" }),
  ).toContainText("Select the address to copy");
  await expect(support.locator("code").last()).toHaveAttribute("tabindex", "0");
  await expect(support.locator("code").last()).toHaveText(solana);
});

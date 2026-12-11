/* global document */
import { chromium } from "@playwright/test";
const browser = await chromium.launch({ headless: true });
const page = await browser.newPage({
  viewport: { width: 1200, height: 630 },
  deviceScaleFactor: 1,
});
await page.goto("http://127.0.0.1:4175/");
await page.evaluate(async () => {
  await document.fonts.ready;
  document.body.innerHTML = `<div style="height:630px;background:#111113;color:#efedf1;padding:68px 76px;box-sizing:border-box;font-family:system-ui;position:relative;overflow:hidden"><div style="display:flex;gap:13px;align-items:center;font:700 33px Bricolage,system-ui"><span style="color:#b5eadc">▥</span> ProTube<span style="font:12px system-ui;color:#acabb5;margin-left:15px">MEDIA DOWNLOAD STUDIO</span></div><h1 style="font:650 76px/1.1 Bricolage,system-ui;letter-spacing:-.04em;margin:50px 0 25px">Your media. Your machine.<br/><span style="color:#b5eadc">Your control.</span></h1><p style="font-size:21px;color:#acabb5;max-width:700px;line-height:1.6;margin:0">A Rust-powered media downloader.<br/>Terminal. Browser. Mobile over LAN.</p><div style="position:absolute;bottom:55px;right:76px;font:13px ui-monospace;color:#d0c3ed">LINUX + WINDOWS x86_64</div><div style="height:3px;position:absolute;bottom:0;left:0;right:0;background:linear-gradient(90deg,#b5eadc,#d0c3ed,#edc1a3)"></div></div>`;
});
await page.screenshot({ path: "public/social-card.png" });
await browser.close();

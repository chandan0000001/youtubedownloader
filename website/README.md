# ProTube official website

Standalone React 19 / TypeScript / Vite website for the published ProTube **v0.1.7** application. This is a product, installation and documentation site. It does not run media downloads and has no backend, accounts, telemetry, analytics or tracking cookies.

Everything here builds separately. It does not use Cargo, replace `../ui`, or participate in the application's embedded frontend or release pipeline. The private website package version is independent of ProTube's application version.

## Local development

Use Node.js **22.18 or newer** (tested with 24.22.1) and npm.

```bash
cd website
npm install
npm run dev
```

For reproducible installs once a lockfile exists, use `npm ci`. Open the local URL printed by Vite.

```bash
npm run typecheck
npm run lint
npm test
npm run build
npm run preview
```

`npm run build` outputs `dist/`. Neither building nor previewing this website builds Rust or the application UI.

## Independent deployment

The owner authorized committing and pushing the website and focused CI-exclusion changes after local verification, with `[skip ci]`. Deployment, application releases, tags and pipeline triggers are not authorized by this website work.

1. Obtain owner approval for the deployment domain, privacy/terms drafts, project-wide software license and reused product illustration rights. No project-wide license was found in the reviewed source.
2. Copy only this directory to a separate website repository, or configure a hosting project with **root directory `website`**. Do not accidentally import application assets, `video-showcase/` or the untracked showcase MP4.
3. Use `npm ci` to install, `npm run build` to build and `dist` as the publish directory. Use a compatible Node version.
4. Set `VITE_SITE_URL` to the approved HTTPS origin (without a subpath) before building. It is public configuration, never a secret. The build generates `robots.txt` and an 18-route `sitemap.xml`; the client sets canonical URLs and route titles/descriptions. The Open Graph image becomes absolute. **Without this setting, builds intentionally remain noindex and disallow crawling.**
5. Vercel: the included `vercel.json` supplies SPA rewrites and security headers. Netlify: `dist/_redirects` and `dist/_headers` do the same. Cloudflare Pages: `_headers` applies; retain SPA fallback behavior and do not supply a root `404.html` that disables it. Verify the provider's current fallback behavior before launch. Other hosts must rewrite non-file routes to `/index.html` and apply the supplied headers.
6. Preview the final production configuration, refresh a deep route, inspect response headers and check all external links before enabling public indexing.

The site assumes hosting at the origin root. CSP allows same-origin code/assets, GitHub API connections and Mux media/CDN connections with blob media/workers. It blocks framing, objects and forms, and allows inline **styles** for Motion. It does not permit inline scripts or remote script CDNs. The Vite production preview uses the same headers for local testing. Provider-specific headers must still be checked on the eventual real deployment. No HSTS claim is made without a real HTTPS deployment.

This is a client-rendered SPA: page metadata updates after JavaScript starts. Social crawlers that do not run JavaScript receive the shared product title/card. For independently indexed article previews, a future prerendering step can generate static HTML per route.

### CircleCI isolation and future website-only pushes

The independent `website/` path is now excluded from application routing on main and feature branches, using the existing no-application-work route. Mixed application changes still receive their normal validation. Explicit validation flags, Windows validation and version-tag workflows retain their existing behavior. Local router/installer/artifact regression tests pass; no live CircleCI pipeline was triggered here.

Path routing happens **after** CircleCI's setup job starts. To prevent CircleCI itself from executing for a normal website-only push, the latest commit must include **`[skip ci]`** (or `[ci skip]`). This is CircleCI's documented pre-execution mechanism: [Skip CI documentation](https://circleci.com/docs/guides/orchestrate/skip-build/). It does not apply to every custom webhook, schedule or fork PR event; those triggers require project-level configuration or an independent website repository. No remote project trigger was changed.

After the separately reviewed CI-exclusion bootstrap, use this process for future website-only commits:

1. Stage **only** `website/` changes. Do not include the original 253 MB showcase file or application files.
2. Include `[skip ci]` in the latest website-only commit message.
3. Run `npm run verify:website-push` from this directory before pushing. It checks all changed paths in the proposed range against the current upstream and checks the latest commit marker. It refuses mixed application/CI changes and does not commit, fetch or push.
4. Review the result and push only when separately authorized. Do not put a CI-skip marker on unvalidated application changes.

The initial CI-exclusion edits are three focused `.circleci` files; their regression suite was run locally. The website remains outside Cargo and the embedded application UI. No website build or test job was added to CircleCI.

## Homepage showcase with Mux adaptive streaming

The owner-provided public Playback ID is `62K3CqmYlzu8CBTsp01eLxXKr9200bwWhVVfExxmO6oxA`. The stream was checked against the uploaded ProTube video: approximately 120 seconds with 360p, 540p, 720p and 1080p renditions.

```text
https://stream.mux.com/62K3CqmYlzu8CBTsp01eLxXKr9200bwWhVVfExxmO6oxA.m3u8
```

No video or playback library is requested on the initial page view. After scrolling toward the preview, a 600px proximity observer prepares a small four-second buffer before it enters view; playback begins at 35% visibility. HLS.js loads as a separate chunk, adapts quality to bandwidth and player dimensions, and uses bounded forward/back buffers. Segment loading stops outside view or in a hidden tab. Playback resumes from its current position when visible again. Browsers without supported Media Source Extensions use native HLS where available; native buffering remains browser-managed. Reduced-motion and Save-Data preferences keep a static version of the supplied loading artwork without requesting the stream.

The homepage starts at **11 seconds**, where the terminal demonstration begins, and loops back to that point. The uploaded 120-second video is unchanged; the preview skips its title/problem introduction. HLS.js begins loading at the demonstration segment, and native HLS seeks after metadata is available. Scroll-away/resume preserves the current position. The page explains the URL → format → local file workflow immediately, so watching the video is optional.

The loading illustration is the owner-supplied “Confused Think About It GIF by Pudgy Penguins” from the local asset pack. The original GIF is only **56,671 bytes** and is copied unchanged; a 10,204-byte still handles offscreen and motion/data preferences. The larger previous jellyfish assets are removed. The image is lazy-loaded and only animates while a visible preview waits for decoded data. There is no minimum display time. A 160ms opacity handoff shows the decoded frame, with no controls or click-to-pause.

The preview is muted, inline and noninteractive. It has no iframe, controls, timeline, timestamp, three-dot menu, transport buttons or click/tap/keyboard playback toggle. Autoplay denial or an unavailable stream fails safely without adding controls. No Mux Player or analytics SDK is included, and no provider API token is required or stored. Mux and its CDN still process media requests, as described on the privacy page.

The original root MP4 and showcase workspace remain untouched and excluded. The large local MP4 derivatives have been removed from the website: Vercel serves only the lightweight site while Mux delivers video segments. Update `src/showcase-media.ts` to change the public ID/stream. Public IDs are not secrets. CSP is aligned with [Mux's playback guidance](https://www.mux.com/docs/core/content-security-policy), without granting upload or analytics domains.

Use **Root Directory: `website`** in Vercel. The checked-in config selects Vite, `npm ci`, `npm run build` and `dist`. Configure the approved `VITE_SITE_URL` before a public build. No deployment was performed.

## Routes

| Route                   | Content                                                      |
| ----------------------- | ------------------------------------------------------------ |
| `/`                     | Landing page and interactive terminal simulation             |
| `/download`             | OS suggestion, manual selection and release assets           |
| `/download/linux`       | Linux binary installation and distribution-specific setup    |
| `/download/windows`     | PowerShell installation and WinGet guidance                  |
| `/download/macos`       | Source-only support and native-validation limits             |
| `/docs`                 | Searchable handbook overview                                 |
| `/docs/installation`    | OS filters, requirements and source compilation              |
| `/docs/cli`             | Terminal commands and progress                               |
| `/docs/browser`         | Local browser studio and delivery modes                      |
| `/docs/lan`             | HTTPS, pairing and mobile access                             |
| `/docs/configuration`   | Settings, storage, staging and environment controls          |
| `/docs/troubleshooting` | Diagnostics and common problems                              |
| `/docs/uninstall`       | Safe removal and preservation rules                          |
| `/docs/lifecycle`       | Native installation, registration, migration and restart     |
| `/docs/instagram`       | Local authentication, cookie import and session limitations   |
| `/changelog`            | v0.1.0–v0.1.7 summaries                                      |
| `/security`             | Architecture, effective boundaries and limitations           |
| `/privacy`              | Website/application data practices; owner-review draft       |
| `/terms`                | Responsible use and unresolved licensing; owner-review draft |
| `/contact`              | Developer Telegram, issues and sanitized bug reports         |

Unknown routes, platforms and guide slugs display a recovery page and noindex metadata. Static SPA fallback naturally returns HTTP 200; true server-level 404 status would require host routing or prerendering beyond the SPA.

## Verified application commands

The site's commands track the **v0.1.7** scripts and CLI implementation.

Linux binary installation:

```bash
curl -fL https://raw.githubusercontent.com/chandan0000001/youtubedownloader/v0.1.7/install.sh -o install.sh
less install.sh
bash install.sh --version v0.1.7
```

Windows binary installation (normal-user PowerShell):

```powershell
Invoke-WebRequest https://raw.githubusercontent.com/chandan0000001/youtubedownloader/v0.1.7/install.ps1 -OutFile install.ps1
Get-Content .\install.ps1
.\install.ps1 -Version v0.1.7
```

Use the script policy allowed by your environment; the site never recommends changing system-wide execution policy. Unix installer requires Python 3; the shown download/review commands use curl and less. Binary users do not need Rust or Node. Installation hands off dependency setup to staged ProTube.

```bash
protube --version
protube --build-info
protube --doctor
protube --doctor --json
protube setup
protube setup --auto
protube setup --manual
protube
protube --port 5050
protube --5173
protube --port auto
protube --port 5050 --lan
protube --check-update
protube update
```

Developer source builds use a tagged git checkout, `bash build.sh` or `.\build.ps1`, plus their documented compiler/toolchain prerequisites. Tagged `uninstall.sh` / `uninstall.ps1` remove only the application and its exclusive install resources. Shared dependencies and user media/configuration/history/cookies remain. This website does not execute any installer, dependency manager or uninstaller.

## Release data and failure behavior

- One six-second bounded GitHub request: `/repos/chandan0000001/youtubedownloader/releases?per_page=20`.
- Ignore rolling `latest`, drafts, prereleases and incomplete/malformed release records. Select the highest complete versioned stable release in that bounded listing.
- Require the four known official asset names and canonical GitHub repository/tag download URLs. Remote notes use lazy-loaded React Markdown with raw HTML and images disabled. Links allow HTTPS only; no injected HTML.
- Cache validated public metadata for one hour in optional local storage. A cache label explains freshness. Refresh bypasses the cache.
- On offline, timeout, rate-limit or invalid response, use the explicitly labeled v0.1.7 snapshot. Asset links stay pinned to the versioned release.
- Future renamed asset formats need a website update; no compatible record in the first 20 releases intentionally uses the snapshot.
- No GitHub token is embedded. Theme and release metadata are the only local-storage entries. Blocking storage is supported.

## Design and skills

The requested GitHub frontend-skill catalog was inspected before installation. Installed and applied UI UX Pro Max, UI Animation, Framer Motion Animator and the catalog's Frontend Design upstream successor, Impeccable. Three.js Animation was inspected; no 3D scene justified its runtime cost, so no Three.js dependency ships.

Typography uses self-hosted, open-licensed Bricolage Grotesque at full width for headings, Manrope for readable body text, and native monospace for code. RGB Fade supplies restrained mint/lilac/peach accents. The terminal demonstration is explicitly a simulation, advances automatically every 900ms, and cycles through its workflows without transport buttons. It stops advancing offscreen or in a hidden tab. Reduced motion disables playback and ambient movement. Motion handles short route transitions. The showcase uses adaptive Mux delivery with a local poster; video binaries and the showcase workspace are excluded.

The Impeccable launcher could not execute in this environment; written guidance, Playwright and Lighthouse supplied the design/QA checks. See `DESIGN.md` for component decisions and asset provenance.

## Browser testing and reports

```bash
npx playwright install chromium
npm run test:e2e
```

The suite serves the production build, so run `npm run build` first. It tests 18 routes, command copies, platform selection, OS hints, docs search/filters/contents/previous/next, 404 recovery, theme persistence, reduced motion, keyboard skip/focus, blocked storage, clipboard rejection, cached metadata, network failure, rate limiting, malicious release records and a real six-second client timeout. Browser screenshots go to `qa/`; temporary traces/reports remain gitignored.

For an isolated browser cache, set `PLAYWRIGHT_BROWSERS_PATH=/tmp/protube-website-browsers` for both installation and tests. Chromium emulation covers 1440×960 desktop, 820×1180 tablet, 390×664 phone plus 320px checks. This is not native Safari, Windows desktop or physical-device testing.

See `qa/REPORT.md` for actual results and remaining limitations. Run Lighthouse against `npm run preview`, using the included development-only dependency. With the preview running on port 4175, `npm run audit:a11y` repeats the 36-combination WCAG audit. It accepts a local `QA_BASE_URL` override and returns failure if violations are found. Raw JSON reports and screenshots are local review artifacts, not part of `dist/`.

### Video regression checks

Regular Playwright checks use a tiny, locally generated sixteen-second HLS test pattern, routed to the public stream hostname in the browser. This exercises real decoding without depending on Mux availability. To explicitly verify the actual uploaded video across desktop, phone and tablet:

```bash
PROTUBE_LIVE_MUX=1 npm run test:e2e -- --grep 'showcase loads on view'
```

This command makes public media requests and records screenshots under `qa/`. The supplied Playback ID is checked in as public configuration, not an API credential. Native Safari and physical-device testing remain separate checks.

## Custom favicon

The owner-requested RGB P/play monogram was generated with the built-in imagegen
tool. Browser PNG favicons (16/32/64px), a multi-size ICO, an Apple touch icon
(180px), and manifest icons (192/512px) are self-hosted. The manifest keeps the
normal browser display; it does not introduce an offline application or service
worker. Icon assets bypass SPA fallback, and PNG filenames carry a source digest
for clean cache updates. The source artwork and exact generation prompt are in
[`assets/branding/`](assets/branding/README.md); the master is excluded from the
production bundle.

## Support continued development

Your support helps us keep building ProTube in the open, maintaining it and
improving it for everyone. Contributions are optional and go directly to the
developer.

- **UPI ID:** `chandanx86@fam`
- **Solana (SOL):** `AaBsnrCH31ScYcPbQnMtjy36eas2bjTheQDnPDzEWZq3` — Solana network.

<img src="public/images/support-upi-f0c794b164a5.png" alt="UPI donation QR for chandanx86@fam" width="220" height="220" />

The website's Contact page includes the original QR, copyable addresses and a
footer entry. The owner confirmed the UPI ID after local decoding verified that
the QR points to the same recipient. Wallet addresses are public configuration
in `src/support.ts`; no payment API, tracking SDK, wallet connection, private
key or transaction handling is added. Support does not introduce a new software
license; the existing licensing caveat remains accurate.

## Published v0.1.7 snapshot

The offline fallback uses the permanent GitHub release date, actual asset sizes and exact published notes. Production #64 built commit `070319108fdd030b400bbdfa19105ad7d74e17f8be6a7916797e91906156e594` from the application tree validated in #63. The permanent tag promotion reuses these artifacts without recompilation. Website and documentation updates use the existing docs-only workflow; they do not rebuild application binaries or change release provenance.

## Lifecycle guides and motion

Light is the default; saved dark preferences remain. Lazy GSAP animates the introduction and viewport section reveals, with route cleanup and reduced-motion support. `/docs/lifecycle` and `/docs/instagram` describe the published lifecycle and local authentication workflows. The website stays independent of Cargo and the embedded application UI. Native interactive Windows 11 desktop and macOS QA remain unverified. Remotion guidance informs editable DOM structure; its video renderer is not added to the static site.

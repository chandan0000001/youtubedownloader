# ProTube website QA report

Reviewed locally on December 11, 2026. Scope: the standalone `website/` frontend and the three previously authorized CircleCI path-exclusion files. ProTube remains v0.1.5. No application code, embedded UI, installers, updater, version, release assets or tags were changed.

## Delivered website

- React, TypeScript and Vite with independent package/lockfile; 18 requested routes, searchable documentation, platform installation guides, release downloads and recovery pages.
- Responsive dark/light layouts, self-hosted full-width Bricolage headings and Manrope body text, safe Markdown release notes, copyable commands and accessible navigation.
- All comparison fields stack vertically on narrow screens; commands and long identifiers wrap without horizontal scrolling. Clipboard contents preserve exact syntax.
- The terminal simulation advances every 900ms, cycles video/audio/setup/update flows, and stops offscreen or in hidden tabs. No transport buttons are present.
- The homepage streams the supplied video through public Mux Playback ID `62K3CqmYlzu8CBTsp01eLxXKr9200bwWhVVfExxmO6oxA`. No iframe, Mux player UI, analytics SDK, click-to-pause, native controls, timeline or three-dot menu is included.
- Video is muted/inline; initial page view requests neither stream nor playback engine. After scrolling toward it, a 600px proximity observer prepares a small four-second buffer. Playback begins at 35% visibility, pauses outside view/hidden tabs, resumes its position, and releases HLS resources on route departure. Reduced-motion and Save-Data preferences remain static.
- Large local MP4 derivatives are removed from the site. The original root MP4 and showcase workspace remain untouched and excluded. The supplied jellyfish clip now supplies an animated loading state until decoded video data is ready.
- CSP permits only the additional Mux playback domains and blob workers/media required by HLS; uploads and analytics domains are not granted. The privacy draft discloses provider media requests/access logs. No API credential is needed.

## Actual streaming investigation

The public master playlist exposes 360p, 540p, 720p and two 1080p renditions. A rendition playlist totals 120.04267 seconds. A public thumbnail visually matches the supplied ProTube video.

The first real-stream browser test uncovered a meaningful compatibility issue: Chromium returned `maybe` for native HLS but failed on this Mux stream. Playback now prefers HLS.js when Media Source Extensions are supported, with native HLS as fallback. The corrected real stream decoded and advanced on desktop, phone and tablet, with no page/console errors. Tests verified scrolling, resumed position, hidden-document handling, inline/muted attributes and absence of controls/click toggles.

A subsequent owner screenshot showed the closing-title poster holding during startup. Preparing only in view required roughly three seconds for engine/manifests/segments in the live tests. Proximity buffering now starts before entry, only after scrolling. In six live Mux checks, measured prepared-start latency was **28ms desktop, 120ms phone and 21ms tablet** after a buffer was ready. These are local Chromium measurements, not a network-wide latency guarantee. Fast jumps and slow connections can still require initial buffering.

## Local validation

| Check                                         | Result                                                                                                                                        |
| --------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------- |
| Production build                              | Passed; independent Vite output, no video binaries                                                                                            |
| TypeScript                                    | Passed, including tests/configuration                                                                                                         |
| ESLint                                        | Passed                                                                                                                                        |
| Prettier                                      | Passed                                                                                                                                        |
| Unit tests                                    | 12 passed: release selection/OS/network, metadata and push guard                                                                              |
| Full browser suite                            | Final rerun recorded below                                                                                                                    |
| Actual public Mux playback/pre-buffer         | 3 current delayed-loader/re-entry checks passed across desktop, phone and tablet in 7.6 seconds; earlier warm-start checks are recorded above |
| Accessibility                                 | Final rerun recorded below                                                                                                                    |
| Local CircleCI/installer/artifact regressions | All 24 Python tests passed; no remote pipeline triggered by these tests                                                                       |
| Runtime npm advisory audit                    | Zero known advisories at installation time; not a security guarantee                                                                          |

Normal browser video regressions use a synthetic four-second HLS fixture with real decoding. Explicit `PROTUBE_LIVE_MUX=1` checks use the public uploaded video. Tests include stream 404, denied autoplay, noninteractive preferences, cleanup on navigation, no initial stream requests and buffered startup without offscreen playback. The full suite also covers all 18 routes, every copyable command, docs filters/search/navigation, release failure/rate limit/timeout, unsafe metadata/Markdown, keyboard focus, theme/storage failures, and a 72-combination route/mobile-width overflow sweep.

## Performance and visual evidence

The standalone production output is approximately **1.7 MiB total**, including the lazy HLS engine. Main JavaScript is about 128.1kB gzip; the separate HLS chunk is 180.5kB gzip and is not part of the initial request. Vite emits a size advisory for that deliberately lazy chunk; it is not a build failure. Video bytes come from Mux as adaptive segments.

A local mobile Lighthouse measurement with Mux integration scored **100 performance, 100 accessibility, 100 best practices and 66 SEO**. The SEO score reflects intentional preview `noindex` until an approved `VITE_SITE_URL` exists. This measurement preceded the small proximity-buffer/inline-link follow-up; it is not a hosted production score. No deployed-domain measurement is claimed.

Major-page screenshots are in this directory. `mux-1440.png`, `mux-390.png` and `mux-820.png` show actual decoded Mux frames without player chrome. The mobile platform/dependency/checksum screenshots document reflow. Native Safari, actual Windows browsers and physical mobile devices were not exercised.

## Verified content and deployment limits

Installation commands and supported CLI flags were checked against tagged v0.1.5 implementation/scripts. Official published binaries are Linux x86_64 and Windows x86_64; macOS is source-only with native validation limitations disclosed. No fake macOS/ARM binaries are advertised. Downloads use permanent versioned GitHub assets with complete offline release-note fallback, bounded requests, validated URLs and a one-hour cache.

The site builds independently with `npm ci` and `npm run build`, outputs `dist/`, and supplies Vercel/Netlify/Cloudflare Pages SPA/security configuration. Deployment is not performed. Public indexing still requires the approved origin. Privacy/terms visibly remain owner-review drafts, and no repository-wide software license was invented. A client-rendered SPA has the documented social-preview and HTTP-404 limitations.

## Git and CircleCI push safety

The owner authorized a coherent GitHub push after validation. The initial push includes the website and three focused, tested CircleCI exclusions. They reuse the existing documentation skip route for website-only changes; mixed app/installer changes, explicit validation and tag workflows retain their existing behavior. The pipeline architecture is preserved; no website build job is added.

CircleCI path routing runs after setup, so it cannot prevent setup execution by itself. The latest push commit must include `[skip ci]` to prevent a normal GitHub push pipeline before execution. The initial CI-exclusion bootstrap is reviewed explicitly; the strict `verify:website-push` command remains for future website-only ranges and intentionally rejects mixed CI/application changes. No force-push, tags, release publication, manual triggers or remote settings changes are part of this task.

A public read-only CircleCI API baseline was obtained before pushing. Verification after push will compare the main branch revision on GitHub and confirm the pipeline list has no entry for the website commit. Existing pipeline #48 is unrelated to these local changes. Custom webhook/schedule/fork exceptions to CI-skip remain documented.

## Follow-up: supplied loading animation and larger presentation

The owner requested the supplied six-second clip as a looping loading GIF, then requested a larger presentation. The loader is now up to **420px tall**, 50% taller than its first 280px presentation, and remains proportional on narrow screens.

- Converted the source to a six-second, 12 FPS GIF (451,193 bytes), with a sharper 288×360 animated WebP preferred by modern browsers (400,370 bytes) and a static 3,672-byte fallback.
- Lazy-loaded the image, while retaining lazy HLS engine/stream preparation. The animation is requested only while the preview is visible and waiting. It changes to a still offscreen, in hidden tabs, after the first frame, or when motion/data preferences disable playback.
- Replaced the frozen poster with the new animation. `loadeddata`/`playing` confirm decoded media before a 160ms opacity handoff. No fixed loading delay, fake percentage, visible controls or click handlers were added. The stage dimensions do not jump.
- Deliberately delayed the manifest, scrolled away and returned. This reproduced an existing race: `stopLoad()` aborted the pending manifest while the ready check prevented any restart. Re-entering now reissues a cancelled manifest before waiting for metadata.
- Production build, TypeScript, lint, formatting and all 12 unit tests passed. **27 targeted browser regressions passed** on desktop, phone and tablet in 13.6 seconds. **Three checks against the actual uploaded Mux stream passed** in 7.6 seconds, including the delayed load/re-entry and decoded-frame handoff. These complement the earlier full-suite baseline; no new full-suite run is claimed.
- Screenshot evidence: `loading-placeholder-1440.png`, `loading-placeholder-390.png`, `loading-placeholder-820.png`. The original media source is not copied into the repository. The obsolete video-title poster is removed. Application and CircleCI files remain unchanged in this follow-up.

## Follow-up: custom generated favicon

Generated the owner-requested RGB P/play favicon using the built-in imagegen tool.
The master and exact prompt are saved under `assets/branding/` outside the shipped
bundle. Public assets include 16/32/64px PNG favicons, a multi-size ICO, a 180px
Apple icon and 192/512px manifest icons. Hashed PNG names avoid the old SVG's
browser cache. Vercel excludes icons, ICO and webmanifest from SPA rewrites.
No application or pipeline file is touched by this follow-up.

The supplied donation QR was decoded locally with temporary jsQR tooling (not a
website dependency). It encodes `chandanx86@fam`, whereas the typed ID was
`chandan86@fam`. The owner confirmed `chandanx86@fam`; the website and both READMEs use that verified recipient.
The supplied Solana address decodes to the expected 32 bytes; this is a format
check, not proof of control or a transaction test. No payment was initiated.

## Follow-up: optional donations

The owner confirmed `chandanx86@fam`, matching the original supplied QR. The
Contact page now has a proportional, lazy-loaded QR, copyable UPI ID and copyable
SOL address (`AaBsnrCH31ScYcPbQnMtjy36eas2bjTheQDnPDzEWZq3`), with a footer link.
Both root `README.md` and `website/README.md` include the same verified details
and QR. Copy denial leaves selectable text. Address wrapping avoids horizontal
scrolling on phones. The copy describes support for continued development in
the open without inventing a software license. Privacy documentation explains
that payment takes place in the user's chosen external app; no payment backend,
wallet SDK, keys or transaction submission is introduced. The supplied QR PNG
is preserved byte for byte.

This follow-up changes only `README.md` and `website/`; no `.circleci` or
application file is modified. The owner requested a push with CI skipped; the
outgoing scope and final commit marker will be checked before pushing.

Final candidate validation after adding donations and the favicon: **70 browser
tests passed, with two intentional project skips**, in 1.5 minutes. All 12 unit
tests, production build, TypeScript, ESLint and formatting checks passed.
The accessibility rerun covered 36 route/theme/viewport combinations with zero
violations. The donation QR decoded to the confirmed UPI ID both at its original
362px size and at the rendered 220px size. Browser tests checked both READMEs,
exact clipboard contents, clipboard denial, responsive address wrapping and all
favicon/manifest assets. This revision was visually reviewed at desktop and
phone sizes. Screenshots include `support-1440.png`, `support-390.png` and
`support-820.png`. No transaction was attempted.

## Follow-up: immediate product value instead of an opening sequence

The owner found the opening seconds wasteful for visitors who keep scrolling.
Inspection showed a title sequence followed by problem framing before the
terminal demo at 11 seconds. The homepage now starts there, including on repeat;
the uploaded Mux asset itself remains untouched. HLS.js starts at that segment
instead of fetching the intro; native HLS seeks when metadata becomes available.
Pausing offscreen and resuming retain the current position. No click controls,
transport buttons, forced wait or artificial progress were introduced.

The section text explains the URL → format → local file workflow immediately.
The loader uses the original owner-supplied “Confused Think About It GIF by Pudgy
Penguins” (56,671 bytes, 21 frames, 960ms loop), replacing the larger jellyfish
assets. A 10,204-byte still handles reduced motion, data saving and offscreen
states. Loading media totals 66,875 bytes rather than 855,235 bytes in the prior
revision. It remains lazy and only animates while a visible preview needs data.
The other supplied GIFs were 3.5–8.8MB and less relevant to the download workflow,
so they were not added to the runtime bundle.

The HLS fixture is now 16 seconds so tests can verify the actual 11-second start,
no introductory segment requests, and repeat behavior. All 24 targeted video
checks passed in 11.4 seconds. All nine actual Mux start/preparation/handoff
checks passed in 13.8 seconds across desktop, phone and tablet. Measured prepared
start latency was 148ms desktop, 169ms phone and 28ms tablet; these are local
measurements, not latency guarantees. Build, TypeScript, lint, formatting and
all 12 unit tests passed. Final full-suite and accessibility results follow.

The loading GIF is copied byte for byte from the supplied asset pack, with its
source attribution recorded here and in DESIGN. The original MP4 and source
assets remain untouched. Changes are confined to `website/` and do not touch
CircleCI, application code, releases, tags or version numbers.

The final full suite after this change passed **73 browser tests**, with two
intentional project skips, in 1.5 minutes. The fresh accessibility audit covered
36 route/theme/viewport combinations with zero violations. The standalone output
is approximately 1.7MiB, down from 2.5MiB; video media remains streamed from Mux.
The unchanged source GIF SHA-256 is
`07d977e4f0f09891fe7b2958841ba8953f4363e97073bce345078d13574dcf38`.
Updated screenshots show the terminal demo as the first video scene and the
small penguin loading state at desktop, phone and tablet sizes.

A separate test against the actual Mux stream sought near the end and verified
that playback restarted at the terminal demo rather than zero, including media
reload after the earlier buffer was discarded. That live replay check passed
in 4.7 seconds. Combined live coverage for this revision is ten checks.

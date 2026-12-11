# ProTube website QA report

Reviewed locally on December 11, 2026. Scope: the standalone `website/` frontend and the three previously authorized CircleCI path-exclusion files. ProTube remains v0.1.5. No application code, embedded UI, installers, updater, version, release assets or tags were changed.

## Delivered website

- React, TypeScript and Vite with independent package/lockfile; 18 requested routes, searchable documentation, platform installation guides, release downloads and recovery pages.
- Responsive dark/light layouts, self-hosted full-width Bricolage headings and Manrope body text, safe Markdown release notes, copyable commands and accessible navigation.
- All comparison fields stack vertically on narrow screens; commands and long identifiers wrap without horizontal scrolling. Clipboard contents preserve exact syntax.
- The terminal simulation advances every 900ms, cycles video/audio/setup/update flows, and stops offscreen or in hidden tabs. No transport buttons are present.
- The homepage streams the supplied video through public Mux Playback ID `62K3CqmYlzu8CBTsp01eLxXKr9200bwWhVVfExxmO6oxA`. No iframe, Mux player UI, analytics SDK, click-to-pause, native controls, timeline or three-dot menu is included.
- Video is muted/inline; initial page view requests neither stream nor playback engine. After scrolling toward it, a 600px proximity observer prepares a small four-second buffer. Playback begins at 35% visibility, pauses outside view/hidden tabs, resumes its position, and releases HLS resources on route departure. Reduced-motion and Save-Data preferences remain static.
- Large local MP4 derivatives are removed from the site. The original root MP4 and showcase workspace remain untouched and excluded. An opening-frame poster avoids presenting the closing title while buffering.
- CSP permits only the additional Mux playback domains and blob workers/media required by HLS; uploads and analytics domains are not granted. The privacy draft discloses provider media requests/access logs. No API credential is needed.

## Actual streaming investigation

The public master playlist exposes 360p, 540p, 720p and two 1080p renditions. A rendition playlist totals 120.04267 seconds. A public thumbnail visually matches the supplied ProTube video.

The first real-stream browser test uncovered a meaningful compatibility issue: Chromium returned `maybe` for native HLS but failed on this Mux stream. Playback now prefers HLS.js when Media Source Extensions are supported, with native HLS as fallback. The corrected real stream decoded and advanced on desktop, phone and tablet, with no page/console errors. Tests verified scrolling, resumed position, hidden-document handling, inline/muted attributes and absence of controls/click toggles.

A subsequent owner screenshot showed the closing-title poster holding during startup. Preparing only in view required roughly three seconds for engine/manifests/segments in the live tests. Proximity buffering now starts before entry, only after scrolling. In six live Mux checks, measured prepared-start latency was **28ms desktop, 120ms phone and 21ms tablet** after a buffer was ready. These are local Chromium measurements, not a network-wide latency guarantee. Fast jumps and slow connections can still require initial buffering.

## Local validation

| Check                                         | Result                                                                  |
| --------------------------------------------- | ----------------------------------------------------------------------- |
| Production build                              | Passed; independent Vite output, no video binaries                      |
| TypeScript                                    | Passed, including tests/configuration                                   |
| ESLint                                        | Passed                                                                  |
| Prettier                                      | Passed                                                                  |
| Unit tests                                    | 12 passed: release selection/OS/network, metadata and push guard        |
| Full browser suite                            | Final rerun recorded below                                              |
| Actual public Mux playback/pre-buffer         | 6 passed across desktop, phone and tablet in 10.2 seconds               |
| Accessibility                                 | Final rerun recorded below                                              |
| Local CircleCI/installer/artifact regressions | All 24 Python tests passed; no remote pipeline triggered by these tests |
| Runtime npm advisory audit                    | Zero known advisories at installation time; not a security guarantee    |

Normal browser video regressions use a synthetic four-second HLS fixture with real decoding. Explicit `PROTUBE_LIVE_MUX=1` checks use the public uploaded video. Tests include stream 404, denied autoplay, noninteractive preferences, cleanup on navigation, no initial stream requests and buffered startup without offscreen playback. The full suite also covers all 18 routes, every copyable command, docs filters/search/navigation, release failure/rate limit/timeout, unsafe metadata/Markdown, keyboard focus, theme/storage failures, and a 72-combination route/mobile-width overflow sweep.

## Performance and visual evidence

The standalone production output is approximately **1.4 MiB total**, including the lazy HLS engine. Main JavaScript is about 127.8kB gzip; the separate HLS chunk is 180.5kB gzip and is not part of the initial request. Vite emits a size advisory for that deliberately lazy chunk; it is not a build failure. Video bytes come from Mux as adaptive segments.

A local mobile Lighthouse measurement with Mux integration scored **100 performance, 100 accessibility, 100 best practices and 66 SEO**. The SEO score reflects intentional preview `noindex` until an approved `VITE_SITE_URL` exists. This measurement preceded the small proximity-buffer/inline-link follow-up; it is not a hosted production score. No deployed-domain measurement is claimed.

Major-page screenshots are in this directory. `mux-1440.png`, `mux-390.png` and `mux-820.png` show actual decoded Mux frames without player chrome. The mobile platform/dependency/checksum screenshots document reflow. Native Safari, actual Windows browsers and physical mobile devices were not exercised.

## Verified content and deployment limits

Installation commands and supported CLI flags were checked against tagged v0.1.5 implementation/scripts. Official published binaries are Linux x86_64 and Windows x86_64; macOS is source-only with native validation limitations disclosed. No fake macOS/ARM binaries are advertised. Downloads use permanent versioned GitHub assets with complete offline release-note fallback, bounded requests, validated URLs and a one-hour cache.

The site builds independently with `npm ci` and `npm run build`, outputs `dist/`, and supplies Vercel/Netlify/Cloudflare Pages SPA/security configuration. Deployment is not performed. Public indexing still requires the approved origin. Privacy/terms visibly remain owner-review drafts, and no repository-wide software license was invented. A client-rendered SPA has the documented social-preview and HTTP-404 limitations.

## Git and CircleCI push safety

The owner authorized a coherent GitHub push after validation. The initial push includes the website and three focused, tested CircleCI exclusions. They reuse the existing documentation skip route for website-only changes; mixed app/installer changes, explicit validation and tag workflows retain their existing behavior. The pipeline architecture is preserved; no website build job is added.

CircleCI path routing runs after setup, so it cannot prevent setup execution by itself. The latest push commit must include `[skip ci]` to prevent a normal GitHub push pipeline before execution. The initial CI-exclusion bootstrap is reviewed explicitly; the strict `verify:website-push` command remains for future website-only ranges and intentionally rejects mixed CI/application changes. No force-push, tags, release publication, manual triggers or remote settings changes are part of this task.

A public read-only CircleCI API baseline was obtained before pushing. Verification after push will compare the main branch revision on GitHub and confirm the pipeline list has no entry for the website commit. Existing pipeline #48 is unrelated to these local changes. Custom webhook/schedule/fork exceptions to CI-skip remain documented.

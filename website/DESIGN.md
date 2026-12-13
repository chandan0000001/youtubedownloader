# ProTube website design

This document applies only to the standalone website. It does not redefine the local application's interface.

## Direction contract

**Thesis.** The visitor sees ProTube's terminal at work and understands the installation path before choosing a platform. Product truth and commands carry the page.

**Own world.** Light editorial surfaces by default, a mint-framed dark terminal, a lilac browser-studio presentation and a deep green lifecycle section. RGB Fade remains inside the terminal. Self-hosted Bricolage display type, Manrope body text and restrained thin borders establish continuity. Code uses real monospace text with browser selection and soft wrapping; copy buttons preserve the original command exactly.

**Story.** Discover the local downloader, choose Linux or Windows binaries or macOS source guidance, inspect the installation command, set up dependencies, and use the handbook. Downloads are linked to official GitHub assets.

**First viewport.** Large, three-line product headline and download action beside a mint-framed terminal simulation. The simulation demonstrates actual workflow stages, advances automatically every 900ms while visible and has workflow tabs without playback controls. A compact engine-to-browser-to-disk footer connects the terminal to the product story. Phones stack the same information in reading order.

**Form.** Code-led product surface; seed: none (pinned). The user specified “Use ProTube's existing RGB Fade terminal identity as the visual foundation,” a premium dark theme, terminal demonstrations and dedicated platform guides.

**Finish.** “unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance”

## Component decisions

- **Persuade:** landing page and download portal use large display text, the terminal mechanism, a real product screenshot and clear calls to action. No decorative 3D scene. The owner-provided showcase uses adaptive Mux delivery; it only plays in view and respects motion/data preferences.
- **Read:** documentation uses a sidebar, local search, platform filters, a table of contents and previous/next navigation. Body copy follows the tagged source documentation. Comparison tables become labeled, stacked records on narrow screens without hiding fields or requiring horizontal swipes.
- **Operate:** platform selection and copy buttons expose selection, failure, loading and confirmation inline. OS detection is only a suggestion; no automatic binary execution or download occurs.
- All content is English. Responsive breakpoints at 1050, 780 and 560px preserve source order. Browser QA includes 320px and light mode.
- GSAP authors the hero entrance and the engine demonstration. A visible-only timeline walks through inspection, storage admission, processing and publication; Video, Audio and Playlist examples switch the URL and output without performing a download. The engine timeline pauses offscreen/in hidden tabs and reduced motion shows the completed static diagram. A one-time lifecycle ledger reveal supports the narrative. No scroll hijacking, mandatory playback, animation dependency or new rendering library is introduced. The existing terminal advances every 900ms while visible; hidden tabs and offscreen views suspend its timer. Workflow tabs remain available without transport controls.
- Light mode runs from 7:00 AM to 4:00 PM GMT+5:30; dark mode runs outside that window. The compact theme control can override the current period until its next scheduled switch. The terminal remains a deliberate dark surface in either theme. Fonts, images and icons are self-hosted or bundled. No remote font request.
- Header, main, navigation and footer are semantic landmarks. The skip link targets a focusable main. Initial load does not steal keyboard focus. Native command text remains selectable when clipboard access is unavailable.
- External links have `noopener noreferrer`. Remote release notes use lazy-loaded Markdown with Manrope body typography, properly spaced headings/lists, and monospace only for code. Raw HTML and remote images are disabled, with HTTPS-only safe links. No analytics, custom cookies or tracking identifiers.

## Asset provenance

| Shipping asset                          | Provenance and processing                                                                                                                                                                                                                                                                                                    |
| --------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `public/fonts/bricolage-variable.woff2` | Official Google Fonts Bricolage Grotesque variable TTF, subset to Latin/English punctuation as WOFF2 with fontTools; instantiated at full width and 32pt optical size, retaining the weight axis to reduce the asset to about 51 KiB. OFL preserved as `Bricolage-OFL.txt`. Display uses full width and 32pt optical sizing. |
| `public/fonts/manrope-variable.woff2`   | Official Google Fonts Manrope variable TTF, subset to Latin/English punctuation as WOFF2 with fontTools; OFL preserved as `Manrope-OFL.txt`.                                                                                                                                                                                 |
| `public/images/studio.webp`             | Existing repository screenshot `assets/download-studio.webp`, reused as the actual local browser studio reference. No developer paths or credentials are visible. Repository-wide and illustration distribution rights require owner confirmation before public deployment.                                                  |
| `public/images/studio-768.webp`         | Responsive 768px WebP derivative of that screenshot, encoded with FFmpeg, quality 84.                                                                                                                                                                                                                                        |
| `public/social-card.png`                | Original ProTube wordmark/headline composition rendered locally in Chromium via `scripts/visual-qa.mjs`; no stock imagery.                                                                                                                                                                                                   |
| `public/favicon.svg`                    | Original geometric RGB bar mark authored for this website.                                                                                                                                                                                                                                                                   |
| Lucide icons                            | Bundled `lucide-react` package; its package license remains in dependencies.                                                                                                                                                                                                                                                 |

Screenshots under `qa/` are browser QA artifacts, not shipped assets. They render simulation fixture text and public product data. The original showcase MP4 and `video-showcase/` directory are excluded. The video streams from Mux and is not bundled. The loading illustration is the owner-supplied “Confused Think About It GIF by Pudgy Penguins” from the asset pack: the original 56,671-byte GIF plus a 10,204-byte static still.

## Finish review

Desktop, tablet and mobile captures were opened and examined for clipping, page hierarchy, command-block overflow, terminal legibility and download-card clarity. A mobile product-frame width issue, unnamed mobile GitHub link, lazy-loading layout shift and a delayed focus race were corrected. Actual automated and Lighthouse results are recorded in `qa/REPORT.md`; unresolved policy/platform limits are explicitly described there and in README.

Verdict: ready for local product review and independent deployment preparation. Public deployment awaits the owner's domain, legal/license and hosting approval. Native browser/physical-device coverage remains limited as documented.

## Mobile reflow and showcase behavior

Narrow comparison tables use labeled records with every original field visible, rather than a horizontal scroller. Commands and release-note code soft-wrap, while copy buttons preserve exact source text. Headings and long identifiers fit narrow viewports without clipping. The homepage tagline is “Lives in your terminal. Comes alive for your media.”

The showcase is the owner-supplied two-minute ProTube video, now delivered through a verified public Mux HLS stream. HLS.js warms a small buffer only after scrolling toward the preview (600px proximity), adapts resolution/bandwidth, uses a worker and bounded buffers, stops loading outside view and is destroyed on route departure. Native HLS is a fallback where Media Source Extensions are unsupported. The homepage skips the uploaded video’s opening title/problem sequence and starts at the terminal demo at 11 seconds, including on repeat. A small, proportional penguin animation occupies the loading state instead of a frozen title. It is lazy-loaded, suspended offscreen and crossfades only after a decoded media frame exists. The 160ms opacity transition is disabled for reduced motion. No provider player, analytics SDK, iframe or video binaries are bundled.

IntersectionObserver controls muted inline playback; there is no scroll animation loop. No visible player chrome or click/tap/keyboard playback toggle is present. Reduced-motion/Save-Data users see the static illustration. Browser denial and stream errors never introduce controls.

The terminal advances every 0.9 seconds automatically, suspending work when offscreen/hidden and respecting reduced motion. All terminal transport controls are removed. Mux CDN requests are disclosed in the privacy draft; provider public IDs are not credentials.

## Full-site continuation

Distribution pages pair clear installation decisions with a procedural Remotion verification/install diagram; macOS receives an explicitly source-only presentation. Each OS guide preserves all copyable commands, dependency and platform caveats. The handbook uses a deep green navigation rail, a guided starting point, icon-supported topic navigation and indexed articles. Phone navigation collapses behind an accessible disclosure instead of requiring horizontal scrolling. Release history uses an anchored version archive. Security/privacy/terms use article indexes and distinct muted surfaces; exact limitations and policy drafts remain explicit. Contact and donation resources retain the original recipient and source QR. Command blocks share a readable dark console treatment, and a four-column footer provides the complete product/guide path.

GSAP contexts own route/nav timelines and revert on navigation or reduced-motion changes. The Remotion Player is lazy, silent and viewport-controlled; its frame-driven vector illustration has a static data-saving/reduced-motion fallback. These are illustration states, not live download telemetry. No backend, application release integration or external rendering provider is introduced.

Typography follow-up: headings retain the full-width Bricolage instance with less compressed tracking and weights around 720–760. Reading text uses Manrope at weight 550, with stronger navigation and darker light-theme foregrounds. Horizontal scaling is avoided; responsive wrapping is verified after the type change.

The homepage now uses a panoramic workspace: a full-width introduction above simultaneous terminal and browser previews. The old side-by-side headline/window and interface-switch tabs are removed. The terminal retains its automatic 900ms sequence and accessible format selection; the actual browser screenshot links to its guide. A sage workspace surface unifies both interfaces, with lilac display type above and complete narrow-screen reflow. The showcase uses a full-frame real poster, earlier stream preparation and a short homepage excerpt; a dedicated recording route preserves access to the full original. The introductory video copy stays product-focused, without announcing its preview duration.

## Homepage replacement — direction contract

**THESIS:** Show terminal and browser as two entry points into one local application; replace the oversized single-window hero.

**OWN-WORLD:** Full-width Bricolage display, lilac emphasis, sage workspace surface, compact charcoal console and actual studio screenshot. Light remains the default; dark uses tinted surfaces with equivalent contrast.

**STORY:** Read the product promise, choose the download action, then understand both interfaces together. Guide links lead to real documentation.

**FIRST VIEWPORT:** Wide title and compact download block above a panoramic workspace; terminal on the left and the larger browser view on the right. On phones the browser precedes the terminal.

**FORM:** seed: none (unavailable). Code-led replacement of the rejected headline/window split.

**FINISH:** unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance

**Review:** Local browser captures examined at 1440, 820, 390 and 320px in both themes. Existing studio imagery is reused with the provenance above; no new illustration or asset service. Terminal behavior, reduced motion, navigation and source/download links remain functional.

## Rust and privacy narrative

The homepage leads with “Built with Rust. Yours to control.”, supported by “Your privacy matters.” and the terminal-first personality. A two-lane GSAP diagram compares a remote service’s data path with ProTube’s host-local processing. Purple denotes a separate service boundary; green denotes the user’s ProTube host and disk. These colors distinguish architectures, not a verdict that every web provider is unsafe.

The comparison explicitly describes third-party requests, GitHub release checks, external-tool boundaries and differences between Linux/Windows protections. It makes no claim of complete security, infection by competitors or anonymous downloading. The original engine illustration remains below, retaining technical depth. Both paths remain visible without animation; motion pauses offscreen/in hidden tabs, reverts on route departure and respects reduced motion. No new raster assets or network services.

The privacy comparison now contrasts a bounded amber warning gesture (a small device shake and two transient glitch lines) with smooth green confirmation rings. The warning explicitly represents a possible risk, not a detected attack. Effects use the existing viewport-controlled GSAP timeline; no browser vibration, sound, large-area flashing or new dependencies. Reduced motion retains readable static warning/control states.

The final privacy treatment uses distinct supplied reaction scenes at the sequence hit: a sly-cat reaction for the remote-service example and a relaxed reaction for local control. These are deliberate editorial reactions rather than footage of hacking. Larger 16–21px node/lane headings, 13–15px explanation text and direct copy replace the earlier small captions. Sources and exact optimized derivatives are documented in assets/privacy-reactions/README.md.

The privacy sequence advances every 0.9 seconds with a shorter loop hold. Comparison labels use stronger weights, and light-theme body text uses deeper purple/green neutrals; dark-theme foregrounds retain readable contrast.

## Total views badge

A small eye-icon badge beside the release link displays aggregate recorded website page views. Tabular numerals, a 34px minimum height, theme-aware colors and wrapping preserve the hero hierarchy at 320px. Unavailable data displays an em dash, not a made-up zero. The badge links to the updated privacy explanation. There is no count-up animation, IP-based deduplication or user identity store.

The website now has one read-only server function for Vercel’s aggregate count. Provider storage owns the total across deployments; the CDN/in-memory cache only reduces reads. Official Vercel Analytics is injected only on the configured production origin, with query/fragment redaction and DNT/GPC handling. Local/preview builds do not collect analytics. The application and release pipeline remain independent.

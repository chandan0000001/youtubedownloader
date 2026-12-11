# ProTube website design

This document applies only to the standalone website. It does not redefine the local application's interface.

## Direction contract

**Thesis.** The visitor sees ProTube's terminal at work and understands the installation path before choosing a platform. Product truth and commands carry the page.

**Own world.** Near-black terminal surfaces, a mint/lilac/peach RGB Fade accent, self-hosted Bricolage display type, Manrope body text, and restrained thin borders. Code uses real monospace text with browser selection and soft wrapping; copy buttons preserve the original command exactly.

**Story.** Discover the local downloader, choose Linux or Windows binaries or macOS source guidance, inspect the installation command, set up dependencies, and use the handbook. Downloads are linked to official GitHub assets.

**First viewport.** Large, three-line product headline and download action beside a working, labeled terminal simulation. The simulation demonstrates actual workflow stages, begins paused, and has manual next/restart controls. Phones stack the same information in reading order.

**Form.** Code-led product surface; seed: none (pinned). The user specified “Use ProTube's existing RGB Fade terminal identity as the visual foundation,” a premium dark theme, terminal demonstrations and dedicated platform guides.

**Finish.** “unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance”

## Component decisions

- **Persuade:** landing page and download portal use large display text, the terminal mechanism, a real product screenshot and clear calls to action. No decorative 3D scene. The owner-provided showcase uses adaptive Mux delivery; it only plays in view and respects motion/data preferences.
- **Read:** documentation uses a sidebar, local search, platform filters, a table of contents and previous/next navigation. Body copy follows the tagged source documentation. Comparison tables become labeled, stacked records on narrow screens without hiding fields or requiring horizontal swipes.
- **Operate:** platform selection and copy buttons expose selection, failure, loading and confirmation inline. OS detection is only a suggestion; no automatic binary execution or download occurs.
- All content is English. Responsive breakpoints at 1050, 780 and 560px preserve source order. Browser QA includes 320px and light mode.
- Motion uses a 200ms route entrance and small pointer hover movement. A low-opacity ambient background animates slowly. The terminal advances every 900ms while visible; hidden tabs and offscreen views suspend its timer. Reduced motion disables playback and ambient movement. Workflow tabs remain available without transport controls.
- Dark and light theme tokens control UI surfaces. The terminal remains a deliberate dark surface in either theme. Fonts, images and icons are self-hosted or bundled. No remote font request.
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

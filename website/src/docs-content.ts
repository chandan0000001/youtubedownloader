import { installLinux, installWindows, sourceBuild, RAW } from "./config";
export type DocSection = {
  title: string;
  text: string[];
  code?: string;
  shell?: string;
  expected?: string;
};
export type Doc = { title: string; intro: string; sections: DocSection[] };
export const docs: Record<string, Doc> = {
  installation: {
    title: "Installation & setup",
    intro:
      "Start with a precompiled binary, then let ProTube check what your system needs.",
    sections: [
      {
        title: "Choose the right installation",
        text: [
          "Linux x86_64 and Windows x86_64 have official precompiled assets. macOS and other architectures need source builds where supported. Native macOS and interactive Windows 11 installer verification remain pending in the release documentation.",
          "Binary installation requires no Rust, Cargo, Node.js, npm, CMake or Visual Studio Build Tools. The Linux installer itself uses Python 3 for HTTPS and JSON verification.",
        ],
      },
      {
        title: "Install on Linux",
        text: [
          "Download from the v0.1.6 tag, inspect the script, and run it without elevating the entire installer.",
        ],
        code: installLinux,
        expected: "The verified binary is installed at ~/.local/bin/protube.",
      },
      {
        title: "Install on Windows",
        text: [
          "Open PowerShell as your normal user. Review the downloaded script before execution. Avoid system-wide execution-policy changes. If local script policy blocks execution, consult your organization’s policy.",
        ],
        code: installWindows,
        shell: "PowerShell",
        expected:
          "The verified binary is installed at %LOCALAPPDATA%\\ProTube\\bin\\protube.exe.",
      },
      {
        title: "Runtime dependencies",
        text: [
          "yt-dlp ≥ 2025.11.12 performs extraction. FFmpeg and FFprobe ≥ 4.4 process and verify media. Deno ≥ 2.3.0 and matching local yt-dlp-ejs components provide full YouTube JavaScript support, while gallery-dl ≥ 1.32.20 enables sandboxed Instagram carousel fallback without blocking YouTube or X.",
          "Official bundled yt-dlp releases include EJS. Distribution packages vary. ProTube distinguishes installed, missing, incompatible, inaccessible and unverified states. It leaves unrestricted remote component downloads disabled.",
        ],
        code: "protube --doctor\nprotube --doctor --json",
        expected: "A local diagnostic report. No network checks are required.",
      },
      {
        title: "Automatic and manual dependency setup",
        text: [
          "Auto Setup displays the missing-only package plan and asks for confirmation. Elevated package installation is requested only where necessary. Rechecks verify real executable availability.",
          "Manual Setup prints commands for the detected platform without installing packages. The interactive assistant offers Recheck, Skip for Now and Quit. Setup uses a lock to coordinate concurrent assistant sessions.",
          "Windows setup refreshes PATH from the Registry, WinGet Links and the user Deno folder before rechecking. A staged installer can hand off to this same native assistant.",
        ],
        code: "protube setup\nprotube setup --auto\nprotube setup --manual",
      },
      {
        title: "Developer source builds",
        text: [
          "Source compilation is a separate workflow requiring Rust, Cargo, Node.js/npm, CMake, Git and a native compiler. Windows needs the MSVC C++ toolchain. Unix/macOS prerequisites may need manual installation.",
        ],
        code: sourceBuild,
      },
      {
        title: "Windows developer compilation",
        text: [
          "From the tagged checkout, use PowerShell with Rust/MSVC, Node.js/npm, CMake, Git and Visual Studio C++ Build Tools available. This is separate from end-user binary installation.",
        ],
        code: "git clone --branch v0.1.6 --depth 1 https://github.com/chandan0000001/youtubedownloader.git\ncd youtubedownloader\n.\\build.ps1",
        shell: "PowerShell",
      },
    ],
  },
  cli: {
    title: "Terminal usage",
    intro:
      "The interactive studio brings format selection, preparation and live telemetry into your terminal.",
    sections: [
      {
        title: "Start the studio",
        text: [
          "Run the command to open the RGB banner and supported URL prompt. Inputs must identify supported media. Bare platform homepages and arbitrary text searches are rejected.",
        ],
        code: "protube",
        expected: "The supported media URL prompt.",
      },
      {
        title: "Open media directly",
        text: [
          "Pass a supported media URL. ProTube prepares metadata and storage concurrently, then asks you to choose a type, available quality and whether to start.",
          "YouTube videos and Shorts, YouTube Music, playlists, Instagram posts/reels/carousels (including /share/ links) and X status URLs are supported. Active livestreams and upcoming premieres are blocked until they finish.",
        ],
        code: 'protube "https://www.youtube.com/watch?v=jNQXAC9IVRw"\n# For an actual playlist URL containing a list parameter\nprotube --playlist "https://www.youtube.com/playlist?list=YOUR_PLAYLIST_ID"',
      },
      {
        title: "Choose video, audio or playlist items",
        text: [
          "Video outputs use MP4 at available quality tiers up to 2160p. Audio choices are MP3, M4A and WAV, with bitrate options where applicable. Thumbnails and cover art depend on the output format.",
          "Choose all playlist items, a range such as 1-5,8, or individual selections. Playlist downloads fall back to the highest available tier when the selected tier is unavailable.",
        ],
      },
      {
        title: "Read progress correctly",
        text: [
          "Transfer events provide downloaded bytes, available totals, speed and ETA. Separate tracks have their own stages. FFmpeg merging, conversion, tagging and publication show indeterminate processing when percentages are unavailable.",
          "The application reports completion after successful processing and final publication. Media-size estimates and peak reservations are different from actual final size.",
        ],
      },
      {
        title: "Shortcuts and build identity",
        text: [
          "Use s for Settings, h for History, d for Diagnostics, c for Contact, u for Update and q to quit. The setup command opens the dependency assistant.",
          "RGB Fade, Aurora, Classic Purple and Monochrome are available. NO_COLOR disables terminal colors and OSC 8 hyperlink escapes.",
        ],
        code: "protube --version\nprotube --build-info\nprotube --settings\nprotube --help",
      },
      {
        title: "Update discovery",
        text: [
          "Release discovery runs asynchronously and caches results in SQLite. Notifications appear at prompt boundaries and skip choices persist. The updater verifies manifest/checksum consistency, stages replacements and preserves rollback behavior.",
        ],
        code: "protube --check-update\nprotube update\n# Explicit developer source fallback\nprotube update --manual",
      },
    ],
  },
  browser: {
    title: "Browser interface",
    intro:
      "Run the web interface from your own ProTube host and use the same download engine.",
    sections: [
      {
        title: "Open a local session & dynamic ports",
        text: [
          "The default browser server binds to loopback. Pass --port <1-65535|auto> or numeric shorthand (--5050, --5173, --8080, --9000) while plain `protube` keeps normal interactive terminal mode. ProTube rejects browser-blocked WHATWG Fetch ports (such as 6000), binds sockets atomically, and suggests an open port on conflicts without terminating other applications.",
          "Every live server verifies Host and Origin headers against its actual bound port and scopes session cookies (protube_session_<port>) per port and instance so concurrent ProTube servers never cross-authenticate.",
        ],
        code: "protube --port 5050\nprotube --5173\nprotube --port auto",
        expected:
          "Requested/bound port summary and a clickable local address such as http://127.0.0.1:5173.",
      },
      {
        title: "Inspect and choose",
        text: [
          "Paste a supported link, analyze it, choose the output format and select playlist items when applicable. Review storage preflight information before starting.",
        ],
      },
      {
        title: "Host or browser delivery",
        text: [
          "Save to Laptop publishes into the host download directory. This Device makes the finished result available through the connected browser. Multi-item delivery may be packaged into ZIP64 archives.",
          "Device delivery uses temporary storage with transfer-aware retention and range requests for resumable transfers. Results eventually expire according to the host’s retention settings.",
        ],
      },
      {
        title: "Queue, history and settings",
        text: [
          "The queue shows jobs and live processing events. Settings and download history are shared through SQLite. Each running application process manages its own live queue.",
          "Browser Settings includes a Dependency Manager with local reports and rechecking. Remote LAN clients are forbidden from executing dependency installation on the host.",
        ],
      },
    ],
  },
  lan: {
    title: "Mobile & LAN",
    intro:
      "Use a phone or another browser on your local network while the host handles downloading and processing.",
    sections: [
      {
        title: "Start the LAN server",
        text: [
          "Keep the host and client on the intended local network. ProTube prints a LAN URL and a short-lived pairing code. It uses HTTPS by default.",
        ],
        code: "protube --port 5050 --lan",
        expected:
          "A LAN URL, certificate fingerprint and pairing code in the terminal.",
      },
      {
        title: "Pair the browser",
        text: [
          "Open the printed LAN address on the client and verify the certificate fingerprint against the host terminal. Locally generated certificates can produce a browser warning. Never accept an unexpected certificate without checking its identity.",
          "Enter the current pairing code. Codes are short-lived and single use. Press Enter in the host terminal to generate a fresh code when required.",
        ],
      },
      {
        title: "Authentication boundaries",
        text: [
          "Authenticated sessions use secure, HttpOnly, SameSite cookies with CSRF checks for state-changing requests. Pairing attempts are rate limited.",
          "Remote clients cannot execute dependency setup. Host-controlled filesystem and cookie settings remain protected by default.",
        ],
      },
      {
        title: "Networking and delivery",
        text: [
          "Allow only the necessary local-network firewall access to the selected port. Do not expose the server to the public internet as a substitute for a managed hosting service.",
          "Choose This Device for browser delivery. HTTPS protects network transport. Shared-LAN access and host permissions remain part of your trust boundary.",
        ],
      },
    ],
  },
  configuration: {
    title: "Configuration",
    intro:
      "Keep output locations, presentation and resource limits aligned with your host.",
    sections: [
      {
        title: "Settings and output folders",
        text: [
          "Open Settings from the terminal or browser to change output root, platform organization, concurrency, default format, quality, thumbnail behavior, cookies and banner theme.",
          "The default media root is Downloads/ProDownloader with YouTube, Music, Instagram and X platform folders when organization is enabled. Canonical paths stay internal while Windows paths are presented without extended-length prefixes.",
        ],
        code: "protube --settings",
      },
      {
        title: "Private staging",
        text: [
          "A .protube_tmp staging root keeps intermediate files on the appropriate filesystem for atomic publication. Unix job directories use private permissions. Windows application staging carries Hidden while preserving existing attributes.",
          "Completed job artifacts are removed. Failed or cancelled jobs are cleaned safely or deferred when files remain locked. Empty roots and required ownership/lock files may persist. Hidden is a presentation attribute, not an access-control boundary.",
        ],
      },
      {
        title: "Storage reservations and watchdog",
        text: [
          "Est. media predicts final media size. Est. peak accounts for coexisting tracks and processing overhead. Reservations are coordinated across processes in SQLite, alongside free-disk reserves.",
          "An adaptive watchdog checks active staging usage and aborts over-limit work. These are soft limits. Fast writes can overshoot between checks; they are not kernel-enforced quotas.",
        ],
      },
      {
        title: "Environment controls",
        text: [
          "PROTUBE_DATA_DIR, PROTUBE_CONFIG_DIR and PROTUBE_CACHE_DIR select application locations. PROTUBE_TEMP_MAX_BYTES defaults to 4 GiB, PROTUBE_MIN_FREE_DISK_BYTES to 1 GiB and PROTUBE_TEMP_TTL_SECS to 1800 seconds.",
          "NO_COLOR disables terminal styling. PROTUBE_BANNER_THEME selects a banner palette. PROTUBE_NO_UPDATE_CHECK disables startup release checks. Consult the tagged repository documentation before changing advanced isolation or storage controls.",
        ],
      },
    ],
  },
  troubleshooting: {
    title: "Troubleshooting",
    intro:
      "Start with local diagnostics, then collect the smallest useful reproduction.",
    sections: [
      {
        title: "A required executable is missing",
        text: [
          "Run doctor to see whether each dependency is installed, missing, inaccessible, incompatible or unverified. Use setup to review repairs. Package-manager records alone do not establish executable availability.",
        ],
        code: "protube --doctor\nprotube setup --manual",
      },
      {
        title: "Windows PATH has not updated",
        text: [
          "Run the native assistant to refresh known Registry and package-manager paths and recheck dependencies. Verify that the actual installed executable launches.",
        ],
        code: "protube setup\nprotube --doctor",
        shell: "PowerShell",
      },
      {
        title: "YouTube extraction is limited",
        text: [
          "Verify both supported Deno and local matching EJS components. Deno alone does not establish EJS support. Third-party platforms can change behavior independently of ProTube. Active livestreams and upcoming premieres are intentionally rejected.",
        ],
      },
      {
        title: "A storage estimate is larger than the final file",
        text: [
          "Format metadata can be approximate. Peak processing storage includes intermediate tracks and safety overhead. Compare actual final bytes with Est. media, and review reservations and usable free space separately.",
        ],
      },
      {
        title: "LAN connection or pairing fails",
        text: [
          "Check the printed LAN address, host firewall, certificate fingerprint and code expiry. Generate a fresh code from the host. Avoid sending pairing codes or session cookies to support channels.",
        ],
      },
      {
        title: "A release request fails",
        text: [
          "GitHub may be unavailable or rate limited. This website falls back to a v0.1.6 snapshot with pinned release links. The application updater also handles unavailable endpoints without treating a failed check as an available update.",
        ],
      },
      {
        title: "Report a reproducible issue",
        text: [
          "Include ProTube version, OS, build information, dependency diagnostic results, steps and relevant sanitized errors. Remove passwords, authentication cookies, tokens, private URLs and personal file paths before posting.",
        ],
        code: "protube --version\nprotube --build-info\nprotube --doctor",
      },
    ],
  },
  uninstall: {
    title: "Safe uninstallation",
    intro:
      "Remove ProTube while preserving shared tools and the media you downloaded.",
    sections: [
      {
        title: "Linux / Unix removal",
        text: [
          "Download and inspect the tagged uninstaller. It removes the application executable and retains the shared ~/.local/bin directory.",
        ],
        code: `curl -fL ${RAW}/uninstall.sh -o uninstall.sh
less uninstall.sh
bash uninstall.sh`,
        expected:
          "The ProTube executable is removed. Shared tools and data remain.",
      },
      {
        title: "Windows removal",
        text: [
          "Close ProTube before removal. A locked executable can prevent deletion. The script removes the application executable and, when empty, its dedicated bin directory and PATH entry.",
        ],
        code: `Invoke-WebRequest ${RAW}/uninstall.ps1 -OutFile uninstall.ps1
Get-Content .\\uninstall.ps1
.\\uninstall.ps1`,
        shell: "PowerShell",
      },
      {
        title: "What stays on your machine",
        text: [
          "Downloaded media, configuration, download history and cookies are preserved. Shared dependencies are preserved even if originally installed by Auto Setup.",
          "This includes yt-dlp, FFmpeg, FFprobe, Deno, Python, Rust, Cargo, Node.js, npm, Git, CMake and Visual Studio Build Tools. No automatic media purge is performed.",
        ],
      },
      {
        title: "Your local data",
        text: [
          "If you later choose to delete application data, first inspect the paths reported by your host configuration. Keep downloaded media separate from application data removal. This website does not issue file-deletion commands.",
        ],
      },
    ],
  },
};

// Practical details derived from the v0.1.6 implementation and source guides.
docs.installation.sections.push(
  {
    title: "What setup modes actually do",
    text: [
      "Binary installation downloads and verifies ProTube itself. Auto Setup is the consent-based dependency repair step. Manual Setup prints commands and links without installing packages. Developer compilation builds the application from source with a compiler toolchain.",
      "The interactive assistant offers Auto, Manual, Recheck, Skip for Now and Quit. Skipping is persisted; it does not make an unavailable extractor usable. Reopen setup whenever you are ready. Settings, history, help and local diagnostics remain useful without a fully ready download environment.",
    ],
  },
  {
    title: "Install permissions and PATH",
    text: [
      "Run the binary installer as your normal user. The app goes to a user-local directory; elevation belongs only to system package installation when your package manager requires it.",
      "Linux installs to ~/.local/bin/protube. Windows installs to %LOCALAPPDATA%\\ProTube\\bin\\protube.exe. Do not add duplicate PATH entries. The installer prints any remaining shell instructions; the native Windows assistant refreshes Registry and WinGet paths before rechecking.",
    ],
  },
);
docs.cli.sections.push(
  {
    title: "Recognize a supported media link",
    text: [
      "Use an actual YouTube watch/Shorts/video or playlist URL, an Instagram post/reel URL, or an X/Twitter status URL. Platform homepages, profile pages without a media item, arbitrary search text, embedded credentials and unsupported protocols are rejected.",
      "A URL being supported does not guarantee that the source is accessible. Private, deleted, restricted or unavailable media can fail extraction. Use only content you are authorized to obtain.",
    ],
  },
  {
    title: "Quality and processing limits",
    text: [
      "Available formats come from source metadata. Choosing a higher tier does not create extra source quality. Separate video/audio tracks need additional peak processing space and an FFmpeg merge.",
      "Audio can be converted to MP3, M4A or WAV. MP3 exposes a 320k option; output format and chosen bitrate do not improve an already compressed source. WAV may be significantly larger than compressed audio.",
    ],
  },
);
docs.browser.sections.push(
  {
    title: "Concurrent work and queue limits",
    text: [
      "Concurrency is configurable in Settings. The scheduler manages active slots and a bounded pending queue; PROTUBE_MAX_PENDING defaults to 32. Adding a job does not override storage admission checks.",
      "A host may run multiple ProTube processes. Storage reservations coordinate their disk usage, while each process owns its own live queue. Closing this website has no effect on the independently running app.",
    ],
  },
  {
    title: "Device downloads and expiry",
    text: [
      "Wait for processing and final publication before downloading a result to the connected browser. A media transfer uses range handling and retention guards, so active transfers are considered during cleanup.",
      "Temporary browser-delivery results are not permanent hosting links. Retention settings and host availability determine whether a result can still be served. Use host-save mode for a persistent media library.",
    ],
  },
);
docs.configuration.sections.push(
  {
    title: "Cookies and authenticated sources",
    text: [
      "Settings supports no cookies, a local cookie file or supported browser cookie sources such as Chrome, Brave, Firefox and Chromium. Cookie use is optional and may allow access through your own authenticated session.",
      "Treat cookie files as credentials. Keep them local, restrict their permissions and never attach them to a public issue. LAN clients cannot alter host cookie/file locations by default.",
    ],
  },
  {
    title: "Read the storage figures",
    text: [
      "Estimated media size predicts final media. Estimated peak storage allows coexisting tracks, conversion and archive overhead. Downloaded bytes describe transfer activity. Actual final size is measured after publication.",
      "Reserved space includes work admitted in other processes. Available storage accounts for host free-space reserves and current reservations. A larger peak estimate than the finished media file is expected and does not establish a leak.",
    ],
  },
);
docs.troubleshooting.sections.push(
  {
    title: "A checksum or manifest verification fails",
    text: [
      "Stop installation and retain your existing executable. Obtain the binary and integrity files from the same official versioned release. Never disable verification or mix rolling and versioned assets.",
      "A same-release checksum detects corruption and inconsistency. It is not an independent publisher signature. Report a persistent mismatch with version, asset names and sanitized error output.",
    ],
  },
  {
    title: "Updating while downloads are active",
    text: [
      "Finish or cancel active jobs before applying an update. Browser update actions reject active downloads and remote LAN application requests. Use the host terminal for update and setup operations.",
      "Update discovery is asynchronous. An available-update notification does not mean an executable has already been replaced. Apply with protube update, then check version and embedded build information.",
    ],
    code: "protube --check-update\nprotube update\nprotube --version\nprotube --build-info",
  },
  {
    title: "Windows cannot run a local script",
    text: [
      "Inspect the downloaded installer and follow your organization’s script policy. Do not change a system-wide execution policy just to follow this guide. A managed policy may require administrator-approved software installation.",
      "The official release also offers a direct Windows executable. Direct use still requires dependency setup and careful integrity verification; downloading an .exe alone does not configure missing FFmpeg or Deno.",
    ],
  },
  {
    title: "Storage admission or output publication fails",
    text: [
      "Check the selected destination volume, available free space, storage reservations, permissions and any filesystem locks. Close another program holding an unfinished Windows file if appropriate, then retry through the app.",
      "Do not delete unknown or active sibling staging directories to force admission. Empty staging roots and ownership/lock files may legitimately remain. Review doctor and sanitized error details before reporting a reproducible problem.",
    ],
  },
);

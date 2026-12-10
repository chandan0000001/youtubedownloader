# Architecture, Implementation & Usage Guide

## 1. Repository Layout

```text
youtubedownloader/
├── Cargo.toml                  # Cargo workspace (crates/core, crates/ytDownloader)
├── install.sh                  # Dependency downloader + release installer
├── assets/                     # Motion graphics (workflow-motion.gif, terminal-demo.gif, browser-ascii.gif)
├── crates/
│   ├── core/                   # Reusable media & download engine (`mediahub-core`)
│   │   └── src/
│   │       ├── detector.rs     # URL classifier (YT, Playlist, YT Music, IG, X) + index range parser
│   │       ├── youtube.rs      # Single video & audio extraction + resolution-tagged naming
│   │       ├── playlist.rs     # Flat playlist inspection + concurrent batch downloader
│   │       ├── search.rs       # `ytsearch` music & video search
│   │       ├── instagram.rs    # Embed/GraphQL JSON extractor + yt-dlp fallback
│   │       ├── twitter.rs      # vxtwitter/fxtwitter JSON API + yt-dlp fallback
│   │       ├── ytdlp.rs        # Subprocess runner + DL_PROG byte telemetry parser
│   │       ├── ffmpeg.rs       # FFmpeg wrapper + MP3/M4A cover art tagging
│   │       ├── queue.rs        # Tokio Semaphore worker pool + ZIP bundling for SendToDevice
│   │       ├── cleanup.rs      # Temp job dir manager + 30-min stale TTL reaper
│   │       └── store.rs        # SQLite persistence (~/.local/share/ytDownloader/db.sqlite)
│   └── ytDownloader/           # Single binary CLI + Axum web server
│       └── src/
│           ├── main.rs         # Clap CLI router (Terminal vs --port Web mode)
│           ├── cli.rs          # Interactive terminal UI + MultiProgress byte HUD
│           ├── ascii_art.rs    # Hermes banner + black 01 binary glyph animation
│           └── web.rs          # Axum HTTP API, SSE events, HTTP Range streaming, QR + PIN
└── ui/                         # React + TypeScript + Vite + Tailwind web/mobile UI
    └── src/
        ├── api/transport.ts    # HTTP fetch + EventSource SSE client
        ├── components/
        │   ├── HermesLogo.tsx  # Animated winged Hermes ASCII emblem
        │   ├── AsciiCanvas.tsx # 4 colored ASCII glyph scenes (Medusa, Hermes, Butterfly, Rocket)
        │   ├── PlaylistPanel.tsx
        │   ├── QueuePanel.tsx
        │   └── SettingsPanel.tsx
        └── App.tsx
```

---

## 2. How Each Feature Is Implemented

### Byte-Level Progress Telemetry
`crates/core/src/ytdlp.rs` passes a structured progress template to `yt-dlp`:
```text
--progress-template download:DL_PROG|%(progress._percent_str)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress._speed_str)s|%(progress._eta_str)s|%(progress.status)s
```
This computes `downloaded_bytes`, `total_bytes`, and `remaining_bytes = total - downloaded` in real time, and detects `Video Track`, `Audio Track`, and `FFmpeg Merging` phases so both the terminal HUD and browser/mobile queue show exact MB/GB remaining.

### Playlist Batch Downloader
`crates/core/src/playlist.rs` runs `yt-dlp --flat-playlist --dump-single-json --yes-playlist` so even 100+ video playlists load metadata in ~1–2 seconds. Users can choose **All**, **Range (`1-10,14`)**, or **Checkboxes**, then download concurrently (bounded by `max_concurrent_jobs`) into `~/Downloads/<Playlist Name>/01 - <Title> [<quality>].mp4`.

### Dual Delivery Mode (Laptop vs. Phone)
- **`save_to_pc`**: Downloads directly into `~/Downloads` (or configured `output_dir`).
- **`send_to_device`**: Downloads into `~/.cache/ytDownloader/tmp/job_<id>/`, bundles multi-file playlists or carousels into a `.zip` if needed, streams to your phone's browser via `GET /api/jobs/{id}/file` with full `Accept-Ranges: bytes` / `206 Partial Content` support, and cleans up the temp directory afterward.

### HTTP / SSE API Endpoints (`--port <PORT>`)
| Method & Path | Description |
| :--- | :--- |
| `GET /api/health` | Checks `yt-dlp`, `ffmpeg`, `pin_required`, and `lan_mode` |
| `POST /api/inspect` | Classifies and inspects any URL, playlist, or search query |
| `GET /api/jobs` | Lists active, queued, and finished jobs |
| `POST /api/jobs` | Enqueues a single, playlist, social, or audio download job |
| `DELETE /api/jobs/:id` | Cancels an active/queued job and kills its child subprocess |
| `GET /api/events` | Server-Sent Events (SSE) stream emitting live `JobRecord` updates |
| `GET /api/jobs/:id/file` | Streams completed download to browser/phone with `Range` support |
| `GET / PUT /api/settings` | Reads or updates persistent SQLite settings |
| `GET / DELETE /api/history` | Lists or clears download history |

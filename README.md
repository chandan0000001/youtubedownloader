# HERMES // ytDownloader

> Single-binary **Rust + React** media & playlist downloader for **Terminal**, **Browser**, and **Mobile** — built for **Arch Linux** (and any Linux/macOS system with `yt-dlp` + `ffmpeg`).

```text
  ▄███▄   ▄█▄   ▄███▄    HERMES // ytDownloader
   ▀█████▄███▄█████▀     Terminal · Browser · Mobile
     ▀███▀ █ ▀███▀       YouTube · Playlists · YT Music · IG · X
       ▀  ▄█▄  ▀         `ytDownloader` (CLI)  |  `ytDownloader --port 5050` (Web/Phone)
```

---

## Motion Graphics & Live Previews

### End-to-End Architecture Flow
![HERMES ytDownloader Workflow Motion Graphic](assets/workflow-motion.gif)

### Terminal Mode — Black `01` Binary ASCII + Byte Telemetry HUD
![Terminal Mode Demo](assets/terminal-demo.gif)

### Browser & Mobile Mode — Colored ASCII Glyph Stage (`Medusa`, `Hermes`, `Butterfly`, `Rocket`)
![Browser & Mobile Colored ASCII Demo](assets/browser-ascii.gif)

---

## Key Features

| Category | Capabilities |
| :--- | :--- |
| **YouTube & Shorts** | `144p`–`2160p` (4K) MP4 (`Title [1080p].mp4` resolution-tagged outputs so qualities never overwrite each other) |
| **Playlist Downloader** | Fast `--flat-playlist` inspection, **All / Range (`1-5,8`) / Checkbox** selection, concurrent queue into `~/Downloads/<Playlist Name>/` |
| **YouTube Music & Search** | `music.youtube.com` links or plain-text song search (`ytsearch`), `MP3` / `M4A` / `WAV` (`128k`, `192k`, `320k`) with embedded cover art |
| **Instagram** | Reels, posts, photos, and multi-item carousels (fast public embed/GraphQL extractor + `yt-dlp` fallback) |
| **X (Twitter)** | Original-quality videos, photos, and GIFs (`vxtwitter` / `fxtwitter` JSON API + `yt-dlp` fallback) |
| **Terminal Mode (`ytDownloader`)** | Interactive prompts, black `01` animated ASCII field, live `Downloaded MB / Remaining MB / Total MB`, `Stage`, `Speed`, `ETA`, `Elapsed` |
| **Browser & Mobile (`--port 5050`)** | Embedded React + Tailwind UI on `#000000` canvas, 4 animated colored ASCII scenes, HTTP `Range` streaming, optional `--lan` QR code & `--pin` |
| **Dual Delivery (Phone ↔ Laptop)** | **Save to Laptop** (`~/Downloads`) for remote-controlling 4K/playlists, or **Download to Device** to stream directly to your phone's browser |

---

## How It Works (Architecture)

```mermaid
flowchart TD
    Input["URL or Song Search Query"] --> Detect["detector.rs: Classify Input"]
    Detect -->|YouTube / YT Music| YT["youtube.rs: yt-dlp + FFmpeg"]
    Detect -->|Playlist ?list=| PL["playlist.rs: Flat Inspect + Batch Semaphore"]
    Detect -->|Song Query| SR["search.rs: ytsearch8"]
    Detect -->|Instagram| IG["instagram.rs: Embed/GraphQL -> yt-dlp"]
    Detect -->|X / Twitter| TW["twitter.rs: vx/fxtwitter -> yt-dlp"]

    YT & PL & SR & IG & TW --> Queue["queue.rs: Tokio Worker Pool + Broadcast Events"]

    Queue -->|Terminal Mode| CLI["cli.rs: 01 Black ASCII + MB Done/Left HUD -> ~/Downloads"]
    Queue -->|Web / Phone Mode| Web["web.rs (Axum): SSE + HTTP Range -> Laptop or Phone"]
```

```mermaid
sequenceDiagram
    participant User as Browser / Phone / Terminal
    participant Core as mediahub-core (Rust)
    participant Tools as yt-dlp + FFmpeg

    User->>Core: Inspect URL or Search Query
    Core->>Tools: --dump-single-json / --flat-playlist / API
    Tools-->>User: Formats, Sizes, or Playlist Items
    User->>Core: Enqueue Download (Save to Laptop or Device)
    loop Real-time Progress
        Tools-->>Core: DL_PROG bytes, total, speed, eta
        Core-->>User: SSE Event / Terminal 01 HUD (Done MB / Left MB)
    end
    Core-->>User: File saved to ~/Downloads or streamed via HTTP Range
```

---

## Installation (Clone & Auto-Download Dependencies)

### Option 1: One-Command Install (Arch Linux & Automatic Dependency Setup)

When someone clones the repository, `./install.sh` automatically checks/installs missing system dependencies (`yt-dlp`, `ffmpeg`, `rust`, `nodejs`, `npm`), downloads all frontend & Rust crate dependencies, compiles the UI + release binary, and installs `ytDownloader` into `~/.local/bin/`:

```bash
git clone https://github.com/chandan0000001/youtubedownloader.git
cd youtubedownloader
chmod +x install.sh
./install.sh
```

### Option 2: Manual Setup (Any Linux / macOS)

1. **Install system prerequisites:**
   - **Arch Linux:**
     ```bash
     sudo pacman -S --needed rust nodejs npm yt-dlp ffmpeg git
     ```
   - **Ubuntu / Debian:**
     ```bash
     sudo apt update && sudo apt install -y curl git ffmpeg nodejs npm python3-pip
     curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
     python3 -m pip install -U yt-dlp
     ```
   - **macOS (Homebrew):**
     ```bash
     brew install rust node yt-dlp ffmpeg
     ```

2. **Install project dependencies & build:**
   ```bash
   git clone https://github.com/chandan0000001/youtubedownloader.git
   cd youtubedownloader

   # 1. Install npm packages and build embedded frontend (ui/dist)
   npm --prefix ui install
   npm --prefix ui run build

   # 2. Download Cargo crates and compile release binary
   cargo build --release

   # 3. Install globally to your user PATH
   mkdir -p ~/.local/bin
   cp target/release/ytDownloader ~/.local/bin/ytDownloader
   chmod +x ~/.local/bin/ytDownloader
   ```

> Make sure `~/.local/bin` is in your `PATH`: `export PATH="$HOME/.local/bin:$PATH"`

---

## Usage

### 1. Terminal Mode (Default)
```bash
ytDownloader
```
- Prompts for a YouTube, Playlist, YouTube Music, Instagram, X link, or song search query.
- Displays the animated black **`01`** ASCII glyph field + live **`Downloaded | Remaining | Total`** byte telemetry, speed, ETA, and elapsed time.
- You can also pass a link directly:
  ```bash
  ytDownloader "https://youtu.be/sRWcJrMTtMI"
  ytDownloader --playlist "https://www.youtube.com/playlist?list=..."
  ```

### 2. Local Website Mode (`--port`)
```bash
ytDownloader --port 5050
```
- Starts the embedded Axum web server at `http://127.0.0.1:5050` and opens your browser automatically (pass `--no-open` to skip opening).

### 3. Mobile / Wi-Fi Remote Mode (`--lan --pin`)
```bash
ytDownloader --port 5050 --lan --pin 1234
```
- Binds to `0.0.0.0:5050`, prints your LAN URL (`http://192.168.x.x:5050`), and renders a **QR code in your terminal** to scan from your phone.
- From your phone browser, toggle between **Save to Laptop** and **Download to Device**.

---

## Documentation Hub

- **[Installation & Dependency Guide](docs/INSTALLATION.md)** — Arch, Ubuntu, Fedora, macOS setup, cookie configuration (`Chrome`/`Brave`/`Firefox`/`cookies.txt`), and troubleshooting.
- **[Architecture, API & Implementation Guide](docs/ARCHITECTURE_AND_USAGE.md)** — Crate breakdown, HTTP/SSE endpoints, playlist & social extraction pipelines, and how the ASCII animations work.

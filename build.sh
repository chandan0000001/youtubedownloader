#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT_DIR"

echo "=== ProTube Developer Build ==="

install_system_deps() {
  local missing=()
  command -v yt-dlp >/dev/null 2>&1 || missing+=(yt-dlp)
  command -v ffmpeg >/dev/null 2>&1 || missing+=(ffmpeg)
  command -v cargo >/dev/null 2>&1 || missing+=(rust)
  command -v npm >/dev/null 2>&1 || missing+=(nodejs npm)
  command -v cmake >/dev/null 2>&1 || missing+=(cmake)
  if ! command -v cc >/dev/null 2>&1 && ! command -v gcc >/dev/null 2>&1; then
    missing+=(gcc)
  fi

  if [ ${#missing[@]} -gt 0 ]; then
    echo "Missing system packages: ${missing[*]}"
    if command -v pacman >/dev/null 2>&1; then
      echo "Installing missing packages via pacman..."
      sudo pacman -S --needed --noconfirm "${missing[@]}"
    else
      echo "Please install: ${missing[*]} using your OS package manager (see docs/INSTALLATION.md), then re-run ./install.sh."
      exit 1
    fi
  fi
}

install_system_deps

echo "[1/3] Installing frontend dependencies & building UI bundle..."
npm --prefix "$ROOT_DIR/ui" ci
npm --prefix "$ROOT_DIR/ui" run build

echo "[2/3] Fetching Rust crates & building release binary..."
cargo build --release --locked --manifest-path "$ROOT_DIR/Cargo.toml"

echo "[3/3] Installing ProTube binary to ~/.local/bin/..."
mkdir -p "$HOME/.local/bin"
cp "$ROOT_DIR/target/release/protube" "$HOME/.local/bin/protube"
chmod +x "$HOME/.local/bin/protube"

echo ""
echo "Done! Installed: $HOME/.local/bin/protube"
case ":$PATH:" in
  *":$HOME/.local/bin:"*) ;;
  *)
    echo "Note: Add ~/.local/bin to PATH in ~/.bashrc or ~/.zshrc:"
    echo "  export PATH=\"\$HOME/.local/bin:\$PATH\""
    ;;
esac
echo ""
echo "Run terminal mode:     protube"
echo "Run browser mode:      protube --port 5050"
echo "Run secure phone LAN:  protube --port 5050 --lan"

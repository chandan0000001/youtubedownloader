#!/usr/bin/env bash
set -euo pipefail

echo "=== ProTube Uninstaller ==="
rm -f "$HOME/.local/bin/protube" "$HOME/.local/bin/hermes" "$HOME/.local/bin/ytDownloader"
echo "Removed ProTube binaries from ~/.local/bin."
echo "Note: Your download history and settings remain intact in ~/.local/share/protube/."
echo "Remove them manually if desired: rm -rf ~/.local/share/protube ~/.cache/protube"

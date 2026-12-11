#!/usr/bin/env bash
set -euo pipefail
target="$HOME/.local/bin/protube"
if [ -L "$target" ]; then
  echo "Refusing to remove a symlink. Inspect $target manually."
  exit 1
fi
if [ -f "$target" ]; then
  # Remove only the application executable. Keep the shared bin directory.
  rm -- "$target"
fi
echo "ProTube removed. Shared dependencies, settings, history, cookies and downloads are preserved."

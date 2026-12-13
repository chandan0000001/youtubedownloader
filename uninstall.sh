#!/usr/bin/env bash
set -euo pipefail
# v0.1.7+ delegates removal to the native ownership-aware lifecycle manager.
command -v python3 >/dev/null || { echo 'Python 3 is required only for legacy-script compatibility. Prefer protube --uninstall.'; exit 1; }
python3 - "$@" <<'PY'
import os
from pathlib import Path
import subprocess
import sys
p=Path.home()/'.local/bin/protube'
for parent in [p,*p.parents]:
    if parent.is_symlink():
        raise SystemExit('Refusing a symlinked uninstall path; inspect manually.')
if not p.exists():
    print('ProTube is already absent. Settings, cookies, media and shared tools are preserved.')
    raise SystemExit(0)
if not p.is_file():
    raise SystemExit('Refusing a non-file executable target.')
try:
    identity=subprocess.check_output([str(p),'--build-info'],text=True,timeout=15)
except (OSError,subprocess.SubprocessError) as e:
    raise SystemExit('Cannot verify legacy ProTube executable; inspect/delete this one file manually: '+str(p)) from e
if not identity.startswith('ProTube v') or 'https://github.com/chandan0000001/youtubedownloader' not in identity:
    raise SystemExit('Target is not a verified ProTube executable.')
help_text=subprocess.check_output([str(p),'--help'],text=True,timeout=15)
if '--uninstall' in help_text:
    # Reconnect the terminal because this Python source is read from stdin.
    with open('/dev/tty','r') as terminal:
        result=subprocess.run([str(p),'--uninstall',*sys.argv[1:]],stdin=terminal,timeout=180)
    raise SystemExit(result.returncode)
print('Legacy ProTube: remove only '+str(p))
print('Preserve: all settings, cookies, history, source checkouts, media and shared dependencies.')
if '--dry-run' in sys.argv:
    raise SystemExit(0)
if '--purge' in sys.argv:
    raise SystemExit('Legacy binaries cannot safely purge. Upgrade first, or inspect data manually.')
try:
    with open('/dev/tty','r') as terminal:
        print('Remove this executable? [y/N] ',end='',flush=True)
        approved=terminal.readline().strip().lower() in ('y','yes')
except OSError:
    raise SystemExit('Interactive confirmation requires a terminal; use --dry-run to inspect.')
if not approved:
    raise SystemExit('Cancelled.')
p.unlink()
print('ProTube removed. All shared dependencies and user data are preserved.')
PY

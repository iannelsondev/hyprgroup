#!/usr/bin/env bash
# Install the hyprgroup bar widget into omarchy-shell for the current user.
#
# Works both from a source checkout and from the packaged copy at
# /usr/share/hyprgroup/omarchy-plugin — it links whichever directory this script lives in.
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
CONFIG="${XDG_CONFIG_HOME:-$HOME/.config}"
DEST="$CONFIG/omarchy/plugins/hyprgroup"

if ! command -v omarchy >/dev/null 2>&1; then
  echo "omarchy not found — this widget needs omarchy-shell (Quickshell)." >&2
  exit 1
fi

omarchy plugin validate "$ROOT"

if [[ -e "$DEST" || -L "$DEST" ]]; then
  if [[ "$(readlink -f -- "$DEST")" != "$ROOT" ]]; then
    echo "Another installation already exists at $DEST; left unchanged." >&2
    exit 1
  fi
else
  mkdir -p -- "$(dirname -- "$DEST")"
  ln -s -- "$ROOT" "$DEST"
fi

if [[ -f "$CONFIG/omarchy/shell.json" ]]; then
  cp -p -- "$CONFIG/omarchy/shell.json" "$CONFIG/omarchy/shell.json.hyprgroup-backup.$(date +%s)"
fi

omarchy-shell shell rescanPlugins
omarchy plugin enable hyprgroup

# Make sure the bar has live data to show.
systemctl --user enable --now hyprgroup-watch.service 2>/dev/null || true

echo "hyprgroup bar widget installed and enabled."
echo "A new .qml widget renders at the next shell start (log out/in, or restart omarchy-shell)."

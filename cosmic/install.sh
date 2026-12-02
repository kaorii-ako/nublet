#!/bin/sh
# Builds Nublet for COSMIC and installs it for this user (or system-wide with PREFIX=/usr and sudo).
set -eu
cd "$(dirname "$0")"
PREFIX="${PREFIX:-$HOME/.local}"
cargo build --release
install -Dm755 target/release/cosmic-applet-nublet "$PREFIX/bin/cosmic-applet-nublet"
install -Dm644 data/dev.kaorii.CosmicAppletNublet.desktop "$PREFIX/share/applications/dev.kaorii.CosmicAppletNublet.desktop"
install -Dm644 data/dev.kaorii.CosmicAppletNublet.svg "$PREFIX/share/icons/hicolor/scalable/apps/dev.kaorii.CosmicAppletNublet.svg"
# cosmic-panel starts applets by the name in Exec, so it has to be on the panel's PATH.
if [ "$PREFIX" != "/usr" ] && [ "$PREFIX" != "/usr/local" ]; then
  sed -i "s|^Exec=.*|Exec=$PREFIX/bin/cosmic-applet-nublet|" "$PREFIX/share/applications/dev.kaorii.CosmicAppletNublet.desktop"
fi
echo "Installed. Add Nublet in Settings > Desktop > Panel > Configure panel applets (Center segment)."
echo "Claude Code hook: open the island, press the gear, then Install (or run: cosmic-applet-nublet --install-hook)."

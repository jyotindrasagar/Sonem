#!/usr/bin/env bash
# Installs Sonem for this user (no root needed): ./install.sh
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
share="${XDG_DATA_HOME:-$HOME/.local/share}"; app="$HOME/.local/lib/sonem"; bin="$HOME/.local/bin"
desktop="$share/applications/sonem.desktop"; icon="$share/icons/hicolor/256x256/apps/sonem.png"
mkdir -p "$app" "$bin" "$(dirname "$desktop")" "$(dirname "$icon")"
install -m 755 "$here/SonemApp" "$here/sonem" "$app/"
install -m 644 "$here/AI_GUIDE.md" "$app/"
install -m 644 "$here/sonem.png" "$icon"
ln -sf "$app/sonem" "$bin/sonem"
cat > "$desktop" <<D
[Desktop Entry]
Type=Application
Name=Sonem
Comment=Sound library
Exec="$app/SonemApp"
Icon=sonem
Categories=AudioVideo;Audio;
D
echo "Installed. Open Sonem from your app menu. It updates itself."

#!/usr/bin/env bash
# dist/Sonem-macos.zip: one Sonem.app for Apple silicon and Intel
set -euo pipefail
v="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
app=dist/Sonem.app/Contents
mkdir -p "$app/MacOS" "$app/Resources" dist/sonem.iconset
for b in SonemApp sonem; do
  lipo -create -output "$app/MacOS/$b" "target/aarch64-apple-darwin/release/$b" "target/x86_64-apple-darwin/release/$b"
done
for s in 16 32 128 256 512; do
  sips -z $s $s assets/sonem-1024.png --out "dist/sonem.iconset/icon_${s}x$s.png" >/dev/null
  sips -z $((s*2)) $((s*2)) assets/sonem-1024.png --out "dist/sonem.iconset/icon_${s}x$s@2x.png" >/dev/null
done
iconutil -c icns dist/sonem.iconset -o "$app/Resources/sonem.icns"
cp AI_GUIDE.md "$app/Resources/"
sed "s/VERSION/$v/" packaging/macos/Info.plist > "$app/Info.plist"
# Signed without an Apple account: enough to run, but macOS asks once whether to trust it.
codesign --force --sign - "$app/MacOS/sonem"
codesign --force --sign - dist/Sonem.app
codesign --verify --strict dist/Sonem.app
ditto -c -k --keepParent dist/Sonem.app dist/Sonem-macos.zip

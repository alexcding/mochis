#!/bin/bash
# Builds target/Mochis.app.
set -euo pipefail
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --locked --release --no-default-features
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
app=target/Mochis.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/Licenses"
install -m 755 target/release/bots "$app/Contents/MacOS/Mochis"
install -m 644 LICENSE "$app/Contents/Resources/Licenses/Mochis.txt"
install -m 644 licenses/OpenBot.md "$app/Contents/Resources/Licenses/OpenBot.md"
install -m 644 avatars/LICENSE "$app/Contents/Resources/Licenses/Bloub.txt"
install -m 644 fonts/OFL.txt "$app/Contents/Resources/Licenses/Inter.txt"
install -m 644 phone/loro/LICENSE "$app/Contents/Resources/Licenses/Loro.txt"
icons=target/Mochis.iconset
rm -rf "$icons"
mkdir "$icons"
for size in 16 32 128 256 512; do
  sips -z $size $size avatars/mochi/icon.png --out "$icons/icon_${size}x$size.png" > /dev/null
  sips -z $((size * 2)) $((size * 2)) avatars/mochi/icon.png --out "$icons/icon_${size}x$size@2x.png" > /dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/Mochis.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Mochis</string>
  <key>CFBundleIdentifier</key><string>local.bots</string>
  <key>CFBundleExecutable</key><string>Mochis</string>
  <key>CFBundleIconFile</key><string>Mochis</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>26.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSFileProviderDomainUsageDescription</key><string>Mochis saves its backups in iCloud Drive when you turn them on.</string>
  <key>NSMicrophoneUsageDescription</key><string>Mochis listens while you dictate or are in a voice chat.</string>
  <key>NSHumanReadableCopyright</key><string>Bots run on OpenBot. Flat, plush, sticker and matrix avatars by Bloub.</string>
</dict></plist>
PLIST
codesign --force --sign - "$app"
codesign --verify --strict "$app"
echo "$PWD/$app"

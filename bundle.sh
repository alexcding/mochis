#!/bin/bash
# Builds target/Mochis.app. VERSION and BUILD are for releases (see release.sh).
set -euo pipefail
cd "$(dirname "$0")"
. ./sparkle.sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --locked --release --no-default-features
version="${VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}"
app=target/Mochis.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/Licenses"
install -m 755 target/release/bots "$app/Contents/MacOS/Mochis"
# The computer-use helper, built again only when its code changed.
helper=target/helper/mochis-computer-use
if [ ! -x "$helper" ] || [ -n "$(find helper -newer "$helper" -type f | head -1)" ]; then
  mkdir -p target/helper
  helper/build.sh "$PWD/$helper"
fi
install -m 755 "$helper" "$app/Contents/MacOS/mochis-computer-use"
install -m 644 helper/LICENSE-Alma.txt "$app/Contents/Resources/Licenses/Alma.txt"
install -m 644 LICENSE "$app/Contents/Resources/Licenses/Mochis.txt"
install -m 644 licenses/OpenBot.md "$app/Contents/Resources/Licenses/OpenBot.md"
install -m 644 licenses/OpenBot-NOTICE.txt "$app/Contents/Resources/Licenses/OpenBot-NOTICE.txt"
# The engine, inside the app: ENGINE_APP if given (a build of our own), or OpenBot's signed release at the version
# src/engine.rs pins, checked by its hash and OpenBot's signature. It goes in as it is, so its signature holds.
engine="${ENGINE_APP:-}"
if [ -z "$engine" ]; then
  engine_version=$(sed -n 's/^pub const VERSION: &str = "\(.*\)";/\1/p' src/engine.rs)
  read -r engine_zip engine_sum < <(grep -o '("OpenBot-[^"]*-arm64.zip", "[0-9a-f]*"' src/engine.rs | sed -E 's/\("([^"]+)", "([0-9a-f]+)"/\1 \2/')
  mkdir -p target/engine
  if [ "$(shasum -a 256 "target/engine/$engine_zip" 2>/dev/null | cut -d' ' -f1)" != "$engine_sum" ]; then
    curl -fsSL --proto '=https' --retry 3 -o "target/engine/$engine_zip" "https://github.com/openbot-hub/openbot/releases/download/v$engine_version/$engine_zip"
    [ "$(shasum -a 256 "target/engine/$engine_zip" | cut -d' ' -f1)" = "$engine_sum" ] || { echo "The engine's download doesn't match its hash" >&2; exit 1; }
  fi
  engine="target/engine/$engine_version/OpenBot.app"
  if [ ! -d "$engine" ]; then
    rm -rf "target/engine/$engine_version"
    ditto -xk "target/engine/$engine_zip" "target/engine/$engine_version"
  fi
  codesign --verify --deep --strict -R '=anchor apple generic and certificate leaf[subject.OU] = "ZTRDTUL87R"' "$engine"
fi
mkdir -p "$app/Contents/Helpers"
# A clone, which takes no room on the same disk.
cp -Rc "$engine" "$app/Contents/Helpers/Mochis Engine.app"
install -m 644 avatars/LICENSE "$app/Contents/Resources/Licenses/Bloub.txt"
install -m 644 fonts/OFL.txt "$app/Contents/Resources/Licenses/Inter.txt"
install -m 644 phone/loro/LICENSE "$app/Contents/Resources/Licenses/Loro.txt"
fetch_sparkle
install_sparkle "$app"
icons=target/Mochis.iconset
rm -rf "$icons"
mkdir "$icons"
for size in 16 32 128 256 512; do
  sips -z $size $size avatars/mochi/icon.png --out "$icons/icon_${size}x$size.png" > /dev/null
  sips -z $((size * 2)) $((size * 2)) avatars/mochi/icon.png --out "$icons/icon_${size}x$size@2x.png" > /dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/Mochis.icns"
# Updates, for a release only: where they are listed, and the key they are signed with (see release.sh).
updates=
if [ -n "${UPDATE_FEED:-}" ] && [ -n "${UPDATE_KEY:-}" ]; then
  updates="  <key>SUFeedURL</key><string>$UPDATE_FEED</string>
  <key>SUPublicEDKey</key><string>$UPDATE_KEY</string>
  <key>SUEnableAutomaticChecks</key><true/>
  <key>SUAutomaticallyUpdate</key><true/>
  <key>SUAllowsAutomaticUpdates</key><true/>
  <key>SUScheduledCheckInterval</key><integer>21600</integer>
"
fi
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Mochis</string>
  <key>CFBundleIdentifier</key><string>com.alexcding.mochis</string>
  <key>CFBundleExecutable</key><string>Mochis</string>
  <key>CFBundleIconFile</key><string>Mochis</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>${BUILD:-$version}</string>
  <key>LSMinimumSystemVersion</key><string>26.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSFileProviderDomainUsageDescription</key><string>Mochis saves its backups in iCloud Drive when you turn them on.</string>
  <key>NSAppleEventsUsageDescription</key><string>A bot wants to use another app on this Mac.</string>
  <key>NSLocalNetworkUsageDescription</key><string>Mochis connects your Macs and your phone to the Mac that runs your bots.</string>
  <key>NSMicrophoneUsageDescription</key><string>Mochis listens while you dictate or are in a voice chat.</string>
  <key>NSHumanReadableCopyright</key><string>Bots run on OpenBot. Flat, plush, sticker and matrix avatars by Bloub. Computer use from Alma.</string>
$updates</dict></plist>
PLIST
# As a release is, but for this Mac only. What is inside first.
sign_sparkle "$app" - --timestamp=none
codesign --force --sign - --options runtime --identifier com.alexcding.mochis.computer-use "$app/Contents/MacOS/mochis-computer-use"
codesign --force --sign - --options runtime --entitlements Mochis.entitlements "$app"
codesign --verify --strict "$app"
echo "$PWD/$app"

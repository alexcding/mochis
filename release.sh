#!/bin/bash
# Makes what a release has: a signed app that Apple has checked, as a disk image and a zip.
#   VERSION=0.1.0 ./release.sh <new folder>
# IDENTITY is a "Developer ID Application" identity, and NOTARY_KEY, NOTARY_KEY_ID and NOTARY_ISSUER
# are an App Store Connect key. Without an IDENTITY the app is signed for this Mac only and Apple isn't
# asked, to try the rest.
set -euo pipefail
cd "$(dirname "$0")"
. ./sparkle.sh
out="${1:?Give a new folder}"
[[ "${VERSION:?Give a VERSION}" =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)$ ]] || { echo "A version looks like 1.2.3: $VERSION" >&2; exit 1; }
# Always larger for a later version.
export VERSION BUILD=$((10#${BASH_REMATCH[1]} * 1000000 + 10#${BASH_REMATCH[2]} * 1000 + 10#${BASH_REMATCH[3]}))
identity="${IDENTITY:--}"
mkdir "$out"
out="$(cd "$out" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# A release updates itself; one for this Mac only doesn't.
if [ "$identity" != - ]; then
  [ -n "$UPDATE_PUBLIC_KEY" ] || { echo "No update key yet. On the release Mac run: $SPARKLE/bin/generate_keys --account $SPARKLE_ACCOUNT, and put the public key in sparkle.sh" >&2; exit 1; }
  fetch_sparkle
  [ "$("$SPARKLE/bin/generate_keys" --account "$SPARKLE_ACCOUNT" -p 2>/dev/null | tail -1)" = "$UPDATE_PUBLIC_KEY" ] \
    || { echo "The keychain's update key '$SPARKLE_ACCOUNT' isn't the one in sparkle.sh" >&2; exit 1; }
  export UPDATE_FEED="https://github.com/$UPDATE_SOURCE/releases/latest/download/appcast.xml" UPDATE_KEY="$UPDATE_PUBLIC_KEY"
fi
./bundle.sh
app="$work/Mochis.app"
ditto target/Mochis.app "$app"
stamp=--timestamp
[ "$identity" != - ] || stamp=--timestamp=none
sign_sparkle "$app" "$identity" "$stamp"
codesign --force --sign "$identity" --options runtime "$stamp" --identifier com.alexcding.mochis.computer-use "$app/Contents/MacOS/mochis-computer-use"
codesign --force --sign "$identity" --options runtime "$stamp" --entitlements Mochis.entitlements "$app"
codesign --verify --strict "$app"

check() {
  [ "$identity" != - ] || return 0
  local answer
  answer="$(xcrun notarytool submit "$1" --key "$NOTARY_KEY" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER" --wait --output-format json)"
  echo "$answer"
  [ "$(plutil -extract status raw - <<< "$answer")" = Accepted ]
}
ditto -c -k --keepParent "$app" "$work/app.zip"
check "$work/app.zip"
[ "$identity" = - ] || xcrun stapler staple "$app"
ditto -c -k --keepParent "$app" "$out/Mochis-$VERSION.zip"

# The list of updates, which names this zip and carries its signature and notes. It goes with the release, and
# the latest release's is the one every Mochis reads.
if [ "$identity" != - ]; then
  mkdir "$work/updates"
  cp "$out/Mochis-$VERSION.zip" "$work/updates/"
  notes="release-notes/$VERSION.md"
  if [ -s "$notes" ]; then cp "$notes" "$work/updates/Mochis-$VERSION.md"; else echo "Bug fixes and improvements." > "$work/updates/Mochis-$VERSION.md"; fi
  "$SPARKLE/bin/generate_appcast" --account "$SPARKLE_ACCOUNT" --embed-release-notes \
    --download-url-prefix "https://github.com/$UPDATE_SOURCE/releases/download/v$VERSION/" "$work/updates"
  grep -q 'sparkle:edSignature' "$work/updates/appcast.xml"
  cp "$work/updates/appcast.xml" "$out/appcast.xml"
fi

mkdir "$work/disk"
ditto "$app" "$work/disk/Mochis.app"
ln -s /Applications "$work/disk/Applications"
disk="$out/Mochis-$VERSION.dmg"
hdiutil create -quiet -volname Mochis -srcfolder "$work/disk" -format UDZO "$disk"
if [ "$identity" != - ]; then
  codesign --sign "$identity" --timestamp "$disk"
  check "$disk"
  xcrun stapler staple "$disk"
  spctl --assess --type execute --verbose "$app"
  spctl --assess --type open --context context:primary-signature --verbose "$disk"
fi
(cd "$out" && shasum -a 256 "Mochis-$VERSION.dmg" "Mochis-$VERSION.zip" > SHA256SUMS && cat SHA256SUMS)

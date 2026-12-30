#!/bin/bash
# Makes what a release has: a signed app that Apple has checked, as a disk image and a zip.
#   VERSION=0.1.0 ./release.sh <new folder>
# IDENTITY is a "Developer ID Application" identity, and NOTARY_KEY, NOTARY_KEY_ID and NOTARY_ISSUER
# are an App Store Connect key. Without an IDENTITY the app is signed for this Mac only and Apple isn't
# asked, to try the rest.
set -euo pipefail
cd "$(dirname "$0")"
out="${1:?Give a new folder}"
[[ "${VERSION:?Give a VERSION}" =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)$ ]] || { echo "A version looks like 1.2.3: $VERSION" >&2; exit 1; }
# Always larger for a later version.
export VERSION BUILD=$((10#${BASH_REMATCH[1]} * 1000000 + 10#${BASH_REMATCH[2]} * 1000 + 10#${BASH_REMATCH[3]}))
identity="${IDENTITY:--}"
mkdir "$out"
out="$(cd "$out" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

./bundle.sh
app="$work/Mochis.app"
ditto target/Mochis.app "$app"
stamp=--timestamp
[ "$identity" != - ] || stamp=--timestamp=none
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

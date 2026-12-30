# Sparkle, which updates Mochis as it does Cascade (MIT, see its LICENSE). Sourced by bundle.sh and release.sh.
SPARKLE_VERSION=2.9.6
SPARKLE_SHA256=52bf9e88cdd972fc0c81501377a880e90d47031bd8ca5462488f843e2609e192
SPARKLE=target/sparkle/$SPARKLE_VERSION
# Releases list their updates here, and sign them with the key that matches this public one. The private key is
# only in the release Mac's keychain, under SPARKLE_ACCOUNT. It was made there with:
#   target/sparkle/2.9.6/bin/generate_keys --account mochis (made on the release Mac, 2026-12-30)
UPDATE_PUBLIC_KEY=BoG3D/cap9gAaJh93u4ZWLvbhvL3dvpReFOj1XHFx4o=
SPARKLE_ACCOUNT="${SPARKLE_ACCOUNT:-mochis}"
UPDATE_SOURCE=alexcding/mochis

# Downloads it once, and only the archive that was checked.
fetch_sparkle() {
  [ -d "$SPARKLE/Sparkle.framework" ] && return 0
  rm -rf "$SPARKLE" && mkdir -p "$SPARKLE"
  curl -fsSL -o "$SPARKLE.tar.xz" "https://github.com/sparkle-project/Sparkle/releases/download/$SPARKLE_VERSION/Sparkle-$SPARKLE_VERSION.tar.xz"
  echo "$SPARKLE_SHA256  $SPARKLE.tar.xz" | shasum -a 256 -c - >/dev/null || { echo "Sparkle's archive isn't the one expected" >&2; rm -f "$SPARKLE.tar.xz"; return 1; }
  tar -xf "$SPARKLE.tar.xz" -C "$SPARKLE" Sparkle.framework bin LICENSE
  rm -f "$SPARKLE.tar.xz"
}

# Into the app, without the services that only a sandboxed app needs.
install_sparkle() {
  mkdir -p "$1/Contents/Frameworks"
  ditto "$SPARKLE/Sparkle.framework" "$1/Contents/Frameworks/Sparkle.framework"
  rm -rf "$1/Contents/Frameworks/Sparkle.framework/Versions/B/XPCServices" "$1/Contents/Frameworks/Sparkle.framework/XPCServices"
  install -m 644 "$SPARKLE/LICENSE" "$1/Contents/Resources/Licenses/Sparkle.txt"
}

# What is inside first, as Sparkle's documentation has it. $1 the app, $2 the identity, $3 the timestamp flag.
sign_sparkle() {
  local framework="$1/Contents/Frameworks/Sparkle.framework"
  codesign --force --sign "$2" --options runtime "$3" "$framework/Versions/B/Autoupdate"
  codesign --force --sign "$2" --options runtime "$3" "$framework/Versions/B/Updater.app"
  codesign --force --sign "$2" --options runtime "$3" "$framework"
}

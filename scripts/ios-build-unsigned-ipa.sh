#!/usr/bin/env bash
set -euo pipefail

# Build an unsigned arm64 iOS .ipa suitable for sideloading (AltStore,
# SideStore, Sideloadly, TrollStore). Must run on macOS with Xcode and
# XcodeGen installed.

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

VERSION="${VERSION:-$(node -p "require('./package.json').version")}"
OUT_DIR="${OUT_DIR:-$ROOT_DIR/build/ios}"
OUT_NAME="${OUT_NAME:-DashBeam-v${VERSION}-ios-unsigned.ipa}"
OUT_IPA="${1:-$OUT_DIR/$OUT_NAME}"
case "$OUT_IPA" in
  /*) ;;
  *) OUT_IPA="$ROOT_DIR/$OUT_IPA" ;;
esac

if ! command -v xcodebuild >/dev/null 2>&1; then
  echo "ERROR: xcodebuild not found (full Xcode is required for iOS builds)." >&2
  exit 1
fi

if ! command -v xcodegen >/dev/null 2>&1; then
  echo "ERROR: xcodegen not found (install via 'brew install xcodegen')." >&2
  exit 1
fi

echo "==> DashBeam iOS unsigned IPA build (v${VERSION})"
echo "    Xcode: $(xcodebuild -version | tr '\n' ' ')"
echo "    Output: ${OUT_IPA}"

# Regenerate the Xcode project cleanly so Info.plist versions and bundle IDs
# always match the synced version in tauri.conf.json / tauri.ios.conf.json.
rm -rf "$ROOT_DIR/src-tauri/gen/apple"

echo "==> Running tauri ios init --ci"
pnpm exec tauri ios init --ci

echo "==> Running tauri ios build --ci --target aarch64 --no-sign --archive-only"
pnpm exec tauri ios build --ci --target aarch64 --no-sign --archive-only

echo "==> Locating archived .app bundle"
APP_BUNDLE="$(find "$ROOT_DIR/src-tauri/gen/apple/build" -maxdepth 6 -path '*.xcarchive/Products/Applications/*.app' -type d | head -n 1 || true)"
if [ -z "$APP_BUNDLE" ]; then
  APP_BUNDLE="$(find "$ROOT_DIR/src-tauri/gen/apple" -maxdepth 7 -name '*.app' -type d | head -n 1 || true)"
fi

if [ -z "$APP_BUNDLE" ] || [ ! -d "$APP_BUNDLE" ]; then
  echo "ERROR: Could not locate DashBeam.app in src-tauri/gen/apple/build" >&2
  find "$ROOT_DIR/src-tauri/gen/apple/build" -maxdepth 4 2>&1 || true
  exit 1
fi

echo "    Found app bundle: $APP_BUNDLE"

INFO_PLIST="$APP_BUNDLE/Info.plist"
if [ ! -f "$INFO_PLIST" ]; then
  echo "ERROR: Missing Info.plist inside $APP_BUNDLE" >&2
  exit 1
fi

EXEC_NAME="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$INFO_PLIST")"
BUNDLE_ID="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$INFO_PLIST")"
SHORT_VER="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$INFO_PLIST")"
EXEC_PATH="$APP_BUNDLE/$EXEC_NAME"

if [ ! -f "$EXEC_PATH" ]; then
  echo "ERROR: Missing main executable at $EXEC_PATH" >&2
  exit 1
fi

echo "    Bundle ID: $BUNDLE_ID"
echo "    Version:   $SHORT_VER"
echo "    Archs:     $(lipo -info "$EXEC_PATH")"

if ! lipo -info "$EXEC_PATH" | grep -q 'arm64'; then
  echo "ERROR: Expected arm64 slice in $EXEC_PATH" >&2
  exit 1
fi

STAGE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/dashbeam-ipa.XXXXXX")"
trap 'rm -rf "$STAGE_DIR"' EXIT

mkdir -p "$STAGE_DIR/Payload"
ditto "$APP_BUNDLE" "$STAGE_DIR/Payload/$(basename "$APP_BUNDLE")"

mkdir -p "$(dirname "$OUT_IPA")"
rm -f "$OUT_IPA"
(
  cd "$STAGE_DIR"
  zip -qr -y "$OUT_IPA" Payload
)

echo "==> Verifying IPA archive integrity"
unzip -tq "$OUT_IPA"
ls -lh "$OUT_IPA"

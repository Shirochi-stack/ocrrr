#!/usr/bin/env bash
# Best-effort, Xcode-project-free iOS bundle: wraps the aarch64-apple-ios ocrrr-gui binary in an
# unsigned Payload/ocrrr.app and zips it as .ipa.
#
# The result is NOT installable as-is: it is unsigned and does not contain onnxruntime (the
# engine loads ONNX Runtime dynamically on iOS). Re-sign with your own certificate (e.g.
# `codesign`, AltStore, Sideloadly) and add an onnxruntime framework to run it.
#
# usage: scripts/package-ios.sh <version> [out-dir]
# prerequisite: cargo build --release -p ocrrr-gui --target aarch64-apple-ios
set -euo pipefail

VERSION="${1:?usage: package-ios.sh <version> [out-dir]}"
OUT="${2:-dist}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

BIN="target/aarch64-apple-ios/release/ocrrr-gui"
[ -f "$BIN" ] || { echo "missing $BIN" >&2; exit 1; }

STAGE="$(mktemp -d)"
APP="$STAGE/Payload/ocrrr.app"
mkdir -p "$APP" "$OUT"
cp "$BIN" "$APP/ocrrr-gui"
chmod +x "$APP/ocrrr-gui"
sed "s/@VERSION@/$VERSION/g" packaging/ios/Info.plist > "$APP/Info.plist"

(cd "$STAGE" && zip -qr "$ROOT/$OUT/ocrrr-$VERSION-ios-arm64-unsigned.ipa" Payload)
echo "wrote $OUT/ocrrr-$VERSION-ios-arm64-unsigned.ipa"

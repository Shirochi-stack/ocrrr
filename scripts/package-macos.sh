#!/usr/bin/env bash
# Build an unsigned (ad-hoc signed) macOS .app bundle for the ocrrr GUI and zip it.
#
# usage: scripts/package-macos.sh <version> [target-triple] [out-dir]
#   version        e.g. 2.0.0
#   target-triple  default: host (binary is read from target/<triple>/release or target/release)
#   out-dir        default: dist
#
# Prerequisite: cargo build --release -p ocrrr-gui [--target <triple>]
# Output: <out-dir>/ocrrr-<version>-macos-<arch>-app.zip   (contains ocrrr.app)
set -euo pipefail

VERSION="${1:?usage: package-macos.sh <version> [target-triple] [out-dir]}"
TARGET="${2:-}"
OUT="${3:-dist}"

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if [ -n "$TARGET" ]; then
  REL="target/$TARGET/release"
else
  REL="target/release"
fi
[ -x "$REL/ocrrr-gui" ] || { echo "missing $REL/ocrrr-gui - run cargo build --release -p ocrrr-gui first" >&2; exit 1; }

case "${TARGET:-$(uname -m)}" in
  aarch64*|arm64*) ARCH=arm64 ;;
  x86_64*)         ARCH=x64 ;;
  *)               ARCH="${TARGET:-unknown}" ;;
esac

APP="$OUT/ocrrr.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$APP/Contents/Frameworks"

cp "$REL/ocrrr-gui" "$APP/Contents/MacOS/ocrrr-gui"
sed "s/@VERSION@/$VERSION/g" packaging/macos/Info.plist > "$APP/Contents/Info.plist"
[ -f packaging/macos/ocrrr.icns ] && cp packaging/macos/ocrrr.icns "$APP/Contents/Resources/ocrrr.icns"

# If the engine links ONNX Runtime dynamically, ship the dylib inside the bundle.
shopt -s nullglob
for lib in "$REL"/libonnxruntime*.dylib; do
  cp "$lib" "$APP/Contents/Frameworks/"
  install_name_tool -add_rpath "@executable_path/../Frameworks" "$APP/Contents/MacOS/ocrrr-gui" 2>/dev/null || true
done
rmdir "$APP/Contents/Frameworks" 2>/dev/null || true

# Ad-hoc signature so Apple Silicon will run it after the user clears quarantine.
# This is NOT a Developer ID signature and the app is not notarized.
codesign --force --deep --sign - "$APP" || echo "codesign failed (non-fatal)" >&2

ZIP="ocrrr-$VERSION-macos-$ARCH-app.zip"
(cd "$OUT" && rm -f "$ZIP" && ditto -c -k --sequesterRsrc --keepParent ocrrr.app "$ZIP")
rm -rf "$APP"
echo "wrote $OUT/$ZIP"

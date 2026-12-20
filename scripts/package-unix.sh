#!/usr/bin/env bash
# Create ocrrr-<version>-<platform>.tar.gz from a release build (Linux / macOS CLI+GUI).
#
# usage: scripts/package-unix.sh <version> <platform-name> [target-triple] [out-dir]
#   e.g. scripts/package-unix.sh 2.0.0 linux-x64 x86_64-unknown-linux-gnu dist
set -euo pipefail

VERSION="${1:?usage: package-unix.sh <version> <platform-name> [target-triple] [out-dir]}"
PLATFORM="${2:?platform name required}"
TARGET="${3:-}"
OUT="${4:-dist}"

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

REL="target/release"
[ -n "$TARGET" ] && REL="target/$TARGET/release"

NAME="ocrrr-$VERSION-$PLATFORM"
STAGE="$(mktemp -d)/$NAME"
mkdir -p "$STAGE" "$OUT"

# Releases ship the GUI only; the CLI (ocrrr-cli) is for source builds.
for exe in ocrrr-gui; do
  [ -x "$REL/$exe" ] || { echo "missing $REL/$exe" >&2; exit 1; }
  cp "$REL/$exe" "$STAGE/"
done
# Bundle ONNX Runtime shared libraries if the engine links them dynamically.
shopt -s nullglob
for lib in "$REL"/libonnxruntime*.so* "$REL"/libonnxruntime*.dylib; do
  cp -P "$lib" "$STAGE/"
done
cp README.md LICENSE "$STAGE/"

tar -C "$(dirname "$STAGE")" -czf "$OUT/$NAME.tar.gz" "$NAME"
echo "wrote $OUT/$NAME.tar.gz"

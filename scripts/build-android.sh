#!/usr/bin/env bash
# Build the ocrrr Android APK locally.
#
# usage: scripts/build-android.sh [--abi arm64-v8a|x86_64|both] [--debug]
# Needs: rustup targets, cargo-ndk, JDK 17, Android SDK (ANDROID_HOME) with NDK
#        (ANDROID_NDK_HOME, or the NDK version below installed under $ANDROID_HOME/ndk).
# Output: packaging/android/app/build/outputs/apk/<release|debug>/*.apk
# The release APK is signed with the debug keystore (OCRRR_KEYSTORE unset) - NOT a store signature.
set -euo pipefail

NDK_VERSION="${OCRRR_NDK_VERSION:-28.2.13676358}"
ABI="arm64-v8a"
BUILD=release
while [ $# -gt 0 ]; do
  case "$1" in
    --abi) ABI="$2"; shift 2 ;;
    --debug) BUILD=debug; shift ;;
    *) echo "unknown arg $1" >&2; exit 2 ;;
  esac
done

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

: "${ANDROID_HOME:=${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}"
export ANDROID_HOME
: "${ANDROID_NDK_HOME:=$ANDROID_HOME/ndk/$NDK_VERSION}"
export ANDROID_NDK_HOME
[ -d "$ANDROID_NDK_HOME" ] || { echo "NDK not found at $ANDROID_NDK_HOME (sdkmanager --install \"ndk;$NDK_VERSION\")" >&2; exit 1; }

case "$ABI" in
  both) ABIS=(arm64-v8a x86_64) ;;
  *)    ABIS=("$ABI") ;;
esac
export OCRRR_ABIS="$(IFS=,; echo "${ABIS[*]}")"

TARGET_FLAGS=()
for a in "${ABIS[@]}"; do
  case "$a" in
    arm64-v8a) rustup target add aarch64-linux-android ;;
    x86_64)    rustup target add x86_64-linux-android ;;
  esac
  TARGET_FLAGS+=(-t "$a")
done

rm -rf packaging/android/app/src/main/jniLibs
mkdir -p packaging/android/app/src/main/jniLibs
PROFILE_FLAG=(); [ "$BUILD" = release ] && PROFILE_FLAG=(--release)
cargo ndk "${TARGET_FLAGS[@]}" -o packaging/android/app/src/main/jniLibs build "${PROFILE_FLAG[@]}" -p ocrrr-gui --lib

cd packaging/android
if [ "$BUILD" = release ]; then ./gradlew assembleRelease; else ./gradlew assembleDebug; fi
find app/build/outputs/apk -name '*.apk'

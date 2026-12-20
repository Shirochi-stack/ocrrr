# Build and packaging scripts

CI (`.github/workflows/ci.yml`, `release.yml`) uses these same scripts. All commands run from the
repository root. Rust comes from `rust-toolchain.toml` (stable + clippy + rustfmt); cross targets
are added on demand with `rustup target add`.

## Desktop (any OS)

    cargo build --release -p ocrrr-cli -p ocrrr-gui
    cargo test --workspace

Binaries: `target/release/ocrrr-cli[.exe]` (CLI) and `target/release/ocrrr-gui[.exe]` (GUI).

### Linux system packages (Debian/Ubuntu)

    sudo apt-get install pkg-config libssl-dev libgtk-3-dev libxkbcommon-dev libwayland-dev \
      libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxcb-xkb-dev libx11-dev \
      libxi-dev libxcursor-dev libxrandr-dev libegl1-mesa-dev libgl1-mesa-dev

### Archives

- Linux/macOS tarball: `scripts/package-unix.sh <version> <platform> [target-triple] [out-dir]`
  (e.g. `package-unix.sh 2.0.0 linux-x64 x86_64-unknown-linux-gnu dist`). Any
  `libonnxruntime*` shared library next to the binaries is bundled.
- Windows zip: see the "Package (Windows zip)" step in `release.yml` (exes, README, LICENSE and
  any `*.dll` found in `target/release`, e.g. onnxruntime when linked dynamically).

## macOS app bundle (unsigned)

    cargo build --release -p ocrrr-gui [--target x86_64-apple-darwin]
    scripts/package-macos.sh 2.0.0 [x86_64-apple-darwin] dist

Uses `packaging/macos/Info.plist` (optionally `packaging/macos/ocrrr.icns`), ad-hoc signs the
bundle and writes `dist/ocrrr-<ver>-macos-<arch>-app.zip`. It is not notarized: users must
right-click > Open the first time (or `xattr -dr com.apple.quarantine ocrrr.app`).

## Android

Prerequisites: JDK 17, Android SDK (`ANDROID_HOME`) with the NDK
(`sdkmanager --install "ndk;28.2.13676358"`), `cargo install cargo-ndk --locked`.

    scripts/build-android.ps1 [-Abi arm64-v8a|x86_64|both] [-Debug]     # Windows
    scripts/build-android.sh  [--abi arm64-v8a|x86_64|both] [--debug]   # Linux/macOS

What it does: `cargo ndk ... build -p ocrrr-gui --lib` writes `libocrrr_gui.so` into
`packaging/android/app/src/main/jniLibs/<abi>/`, then the Gradle wrapper in `packaging/android`
builds the APK (NativeActivity, `android.app.lib_name=ocrrr_gui`, minSdk 26). The
`onnxruntime-android` AAR supplies `libonnxruntime.so`, packaged with legacy (extracted) JNI
packaging so the engine can `dlopen("libonnxruntime.so")`. The ORT version defaults to 1.32.0 and
can be overridden with `OCRRR_ORT_VERSION` - it must match the ABI of the `ort` crate version in
`ocrrr-engine`.

Signing: without `OCRRR_KEYSTORE` the release APK is signed with the auto-generated Android debug
key. Release CI signs with the permanent ocrrr key from repository secrets (tag builds fail without
it, and check the certificate fingerprint). The APK is for sideloading; it is not a store build.

## iOS (best effort)

    rustup target add aarch64-apple-ios
    cargo build --release -p ocrrr-gui --target aarch64-apple-ios
    scripts/package-ios.sh 2.0.0 dist

Produces an unsigned `.ipa` wrapper without ONNX Runtime; it must be re-signed and given an
onnxruntime framework before it can run on a device. CI marks this job `continue-on-error`.

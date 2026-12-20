# ocrrr Android packaging

Build: `scripts\build-android.ps1 -Abi x86_64 -Debug` (emulator) or `-Abi arm64-v8a` (phones).
The APK is a NativeActivity (`hasCode=false`) that loads `libocrrr_gui.so`; `libonnxruntime.so`
comes from the onnxruntime-android AAR (its Java `TelemetryInitializer` provider is removed in
the manifest because the app has no dex code).

Storage: models and settings live in the app's private dir; inputs go in
`/sdcard/Android/data/io.github.shirochi.ocrrr/files/Pictures/` and results in `.../files/ocrrr/`.

## Debug autorun hook

If `/sdcard/Android/data/io.github.shirochi.ocrrr/files/ocrrr_autorun.json` exists at launch, the
app reads it, deletes it and starts a job right away (harmless when the file is absent):

    {"inputs": ["/sdcard/Android/data/io.github.shirochi.ocrrr/files/Pictures"], "output_dir": "", "job_name": "demo"}

`output_dir` and `job_name` are optional. Example:
`adb -s <serial> push ocrrr_autorun.json /sdcard/Android/data/io.github.shirochi.ocrrr/files/` then
`adb -s <serial> shell am start -n io.github.shirochi.ocrrr/android.app.NativeActivity`.

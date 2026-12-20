# ocrrr

Batch OCR for images: screenshots, scans, webtoon strips, novel pages. Point it at a folder of images and get one
HTML / text / Markdown / JSON file per image, or a single EPUB.

**ocrrr 2.0 reads images locally and offline by default.** It downloads small PaddleOCR-family ONNX models from
Hugging Face once, picks the right one for the source language ("Auto"), and runs them on your CPU with
[ONNX Runtime](https://onnxruntime.ai/). No account, no API key, no data leaves your machine. Cloud and server
models (Gemini, GPT, Claude, Grok, Google Cloud Vision, LM Studio, Ollama) are still there when you want them.

Version 2.0.0 is a Rust rewrite: one native app (`ocrrr-gui`, Windows / macOS / Linux / Android), no Python and no Qt.
Releases ship the app only; a command-line tool (`ocrrr-cli`) is in the repo for people who build from source.

![ocrrr main window, dark theme](docs/screenshots/main-dark.png)

## Features

- **Local, offline OCR by default** with 14 built-in recognizers (PaddleOCR PP-OCRv5 / PP-OCRv4 and Qota-OCR) running on
  ONNX Runtime.
- **Model "Auto"**: chooses a recognizer from the source language (see [How Auto works](#how-auto-and-language-detection-work)).
- **Language auto-detect**: `--lang auto` (the default) reads a sample of lines from the first image with a few probe
  models and picks the language, for example kana means Japanese, Hangul means Korean.
- **Text detector for non-prose pages**: plain prose pages are cut into lines by ink rows; pages with panels, speech
  bubbles or scattered text go through a DB text detector (PP-OCRv5, downloaded on demand; `--no-detector` turns it off).
- **Custom Hugging Face models**: `--model hf:<owner/name>` (or `owner/name/folder`, or a huggingface.co URL) installs any
  ONNX CTC recognizer. GGUF-only repositories are refused with a clear message.
- **All cloud providers kept**: Google Cloud Vision, Gemini, OpenAI and OpenAI-compatible endpoints, Anthropic Claude,
  xAI Grok, LM Studio, Ollama. Streaming, optional thinking / reasoning parameters, prompt overrides.
- **Smart chunking**: tall images are split at line boundaries (with overlap fallback), truncated chunks are re-split
  automatically, overlapping text is fuzzy de-duplicated (`--cut-dedupe`).
- **Resume**: `progress.json` per job; re-running skips finished images. Ctrl-C saves progress.
- **Dry run**: print the chunk plan and estimated API calls without OCR.
- **Output formats**: HTML, plain text, Markdown, JSON. **EPUB** export of a whole job.
- **Cleanup rules**: regex find/replace (lookaround and backreferences supported), applied during OCR or afterwards to
  existing results (with `.bak` backups). Skip-pinyin / skip-romanization line filters.
- **Model compare** (GUI): run two models side by side on one image.
- **Profiles** (GUI): save and recall whole sets of settings.
- **Encrypted API key** storage: keys are written to `settings.json` only as AES-256-GCM ciphertext; the key file lives
  next to it with owner-only permissions on Unix.
- **GUI** with drag and drop, results browser, chunk preview, model manager, light and dark themes, and a layout that
  works at phone width.

## Screenshots

| | |
|---|---|
| ![Light theme](docs/screenshots/main-light.png) | ![Models window](docs/screenshots/models.png) |
| Light theme | Local model manager: installed models show a check mark and Remove, the rest show Install |
| ![Results browser](docs/screenshots/results.png) | ![Chunk preview](docs/screenshots/preview.png) |
| Results browser, showing real local OCR output of a Korean test page | Chunk preview: choose the chunk height and see where tall images are cut |

Narrow layout (400 px wide, the same layout the Android app uses):

<img src="docs/screenshots/mobile.png" alt="ocrrr at phone width" width="300">

The results shown here come from a real run on pages rendered for testing (Korean, English and Japanese prose).
The "Demo Novel" entries in the other windows are the GUI's built-in `--demo` data.

### Command line

The command-line tool is not in the release downloads; build it from source (see
[Building from source](#building-from-source)).

```console
$ ocrrr-cli --list-models
Local models (offline, ONNX) in C:\Users\you\AppData\Local\ocrrr\models:
  key                      state           size  name                               languages
  qota                     installed    27.1 MB  Qota-OCR: Korean + Chinese/Japanese/English (27 MB) ko,ja,zh,zh-tw,en
  ppocrv5-korean           -            13.4 MB  PP-OCRv5 Korean (13 MB)            ko,en
  ppocrv5-chinese          installed    84.5 MB  PP-OCRv5 Chinese + Japanese + English (84 MB) zh,zh-tw,ja,en
  ppocrv5-chinese-mobile   -            16.6 MB  PP-OCRv5 mobile Chinese + Japanese + English (17 MB) zh,zh-tw,ja,en
  ...
Text detectors (used for non-prose pages; disable with --no-detector):
  ppocrv5-det              installed    88.0 MB  PP-OCRv5 server detector (88 MB)
  ...
```

A real run on three test pages (Korean, English, Japanese), model and language chosen automatically:

```console
$ ocrrr-cli ./book --output-dir ./out --job-name novel --epub
Found 3 image(s); results -> out/OCR Results/novel
[0/3]
-> page-001
Detected language: Korean (score 0.97)
  OK chunk_0001 (4 line(s))
  Saved -> out/OCR Results/novel/page-001.html (2 blocks)
[1/3]
-> page-002
  OK chunk_0001 (5 line(s))
  Saved -> out/OCR Results/novel/page-002.html (1 blocks)
[2/3]
-> page-003
  OK chunk_0001 (3 line(s))
  Saved -> out/OCR Results/novel/page-003.html (1 blocks)
[3/3]
Exported EPUB -> out/OCR Results/novel/novel.epub
Done: 3 processed, 0 skipped, 0 failed.
```

What came out (`page-001.html` body, `page-002.html` body, `page-003.html` body):

```html
<p>그는 오래된 도서관의 문을 천천히 열었다. 먼지 냄새가 코끝을 스쳤고, 창문 사이로 희미한 아침 햇살이 바닥에 길게 누웠다.</p><p>"누구 있어요?" 그의 목소리가 울렸다.</p>
<p>The rain had not stopped for three days. Maria stood by the window and watched the street turn into a slow grey river. Somewhere a church bell struck nine, and the town pretended not to hear it.</p>
<p>彼女は静かに本を閉じて、窓の外を見つめた。夕日が街の屋根を赤く染めていた。明日もきっと晴れるだろうと、彼女は思った。</p>
```

```console
$ ocrrr-cli --detect-language page-003.png
Detected language: Japanese (score 1.00)

$ ocrrr-cli ./book --dry-run
[DRY RUN MODE] No OCR or API calls will be made.
  page-001.png: 1 chunk(s)
  page-002.png: 1 chunk(s)
  page-003.png: 1 chunk(s)
Images: 3
Total chunks: 3
Estimated API calls: 0
```

(The language is detected once per job from the first image and reused, which is why `page-002` has no
detection line. Pages in a different language later in a batch are re-detected when scores collapse. For mixed batches
pass `--lang` explicitly or run them as separate jobs.)

## Installation

Download from the [GitHub Releases](https://github.com/Shirochi-stack/ocrrr/releases) page of
<https://github.com/Shirochi-stack/ocrrr>. Every release also has a `SHA256SUMS.txt`. Replace `2.0.0` below with the
version you download.

| Platform | File | Notes |
|---|---|---|
| Windows x64 | `ocrrr-2.0.0-windows-x64.zip` | Unzip anywhere and run `ocrrr-gui.exe`; keep the DLLs next to it. |
| macOS Apple Silicon | `ocrrr-2.0.0-macos-arm64-app.zip` (`ocrrr.app`), `ocrrr-2.0.0-macos-arm64.tar.gz` (bare `ocrrr-gui` binary) | Unsigned and not notarized, see below. Needs macOS 13.4 or newer. |
| macOS Intel | `ocrrr-2.0.0-macos-x64.tar.gz`, `ocrrr-2.0.0-macos-x64-app.zip` | Cross-compiled, untested on hardware. Microsoft no longer ships ONNX Runtime for Intel Macs, so local OCR needs `brew install onnxruntime` (or `libonnxruntime.dylib` next to the binary, or `ORT_DYLIB_PATH`); cloud models work without it. |
| Linux x64 | `ocrrr-2.0.0-linux-x64.tar.gz` | Built on Ubuntu 24.04 (needs glibc 2.38 or newer, e.g. Ubuntu 24.04+, Debian 13, Fedora 39+). Needs runtime libraries, see below. |
| Android (arm64) | `ocrrr-2.0.0-android-arm64.apk` | Sideload. Updates install in place (from 2.0.1). |
| Android (x86_64, emulator) | `ocrrr-2.0.0-android-x86_64.apk` | For emulators; optional in CI. |
| iOS | `ocrrr-2.0.0-ios-arm64-unsigned.ipa` (best effort) | Not a usable app, see below. |

### Windows

Unzip and run `ocrrr-gui.exe`.
Windows SmartScreen may warn about an unsigned download; choose "More info", then "Run anyway".

### macOS

The `.app` and the binaries are not signed with a Developer ID and not notarized (they are ad-hoc signed only).
Gatekeeper will refuse to open them until you remove the quarantine flag:

```sh
tar -xzf ocrrr-2.0.0-macos-arm64.tar.gz
xattr -dr com.apple.quarantine ocrrr-2.0.0-macos-arm64        # bare GUI binary
# or, for the app bundle:
unzip ocrrr-2.0.0-macos-arm64-app.zip
xattr -dr com.apple.quarantine ocrrr.app
open ocrrr.app
```

### Linux

```sh
tar -xzf ocrrr-2.0.0-linux-x64.tar.gz
cd ocrrr-2.0.0-linux-x64
./ocrrr-gui
```

Besides glibc 2.38+ (and any `libonnxruntime*.so` shipped in the archive), the app needs the usual desktop libraries: GTK 3 (for file dialogs), `libxkbcommon`, and either X11 (`libx11`, `libxcursor`, `libxrandr`,
`libxi`) or Wayland, plus an OpenGL/EGL driver (`libegl1`, `libgl1`). On Debian/Ubuntu:

```sh
sudo apt install libgtk-3-0 libxkbcommon0 libx11-6 libxcursor1 libxrandr2 libxi6 libegl1 libgl1
```

### Android

![ocrrr on Android](docs/screenshots/android.png)

Download the APK, allow "Install unknown apps" for your browser or file manager, and open it. From 2.0.1 on, every
release is signed with the same ocrrr key, so a new APK installs over the old one and keeps your settings and models.
2.0.0 was signed with a one-off key: if you have 2.0.0 installed, uninstall it once before installing a newer release.
It is not a Play Store build. The app bundles ONNX Runtime
(`onnxruntime-android`) and downloads models into its private storage on first use. Output goes to the app's own folder
under `Pictures/ocrrr`.

### iOS

ocrrr is **not shipped as an iOS app.** The release workflow makes a best-effort, unsigned `.ipa` wrapper around the GUI
binary, but it contains no ONNX Runtime and is not installable as is. You would have to re-sign it with your own
certificate (AltStore, Sideloadly, `codesign`) and add an onnxruntime framework yourself. Treat it as a build experiment,
not a supported platform.

## Building from source

Needs Rust 1.85 or newer (`rust-toolchain.toml` pins the toolchain).

```sh
git clone https://github.com/Shirochi-stack/ocrrr
cd ocrrr
cargo build --release -p ocrrr-cli -p ocrrr-gui
# target/release/ocrrr-cli  and  target/release/ocrrr-gui
```

On Linux install the GUI build dependencies first:
`pkg-config libssl-dev libgtk-3-dev libxkbcommon-dev libwayland-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxcb-xkb-dev libx11-dev libxi-dev libxcursor-dev libxrandr-dev libegl1-mesa-dev libgl1-mesa-dev`.

**Android** (Windows, from the repo root): install rustup targets, `cargo install cargo-ndk --locked`, JDK 17 and the Android
SDK with NDK 28.2.13676358, then

```powershell
scripts\build-android.ps1                 # arm64-v8a release APK
scripts\build-android.ps1 -Abi both -Debug
```

The APK is signed with the debug keystore unless `OCRRR_KEYSTORE` (and `OCRRR_KEYSTORE_PASSWORD`, `OCRRR_KEY_ALIAS`,
`OCRRR_KEY_PASSWORD`) are set; a debug-signed APK cannot update a released install. Release CI signs with the permanent
key from the `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD` and `ANDROID_KEY_ALIAS` repository secrets. The Gradle project is in `packaging/android`.

Packaging helpers used by the release workflow: `scripts/package-unix.sh`, `scripts/package-macos.sh`,
`scripts/package-ios.sh`.

### Workspace layout

| Crate | Purpose |
|---|---|
| `ocrrr-engine` | page cutting, paragraph assembly, CTC recognizer and DB detector on `ort`, `LocalReader` |
| `ocrrr-models` | model registry, `Language`, Hugging Face downloads with sha256 and `ready.json` |
| `ocrrr-cloud` | cloud and server providers |
| `ocrrr-core` | job pipeline, chunking, output formats, cleanup rules, EPUB, settings, `LocalOcr` |
| `ocrrr-cli` | the `ocrrr-cli` binary |
| `ocrrr-gui` | the `ocrrr-gui` binary (eframe / egui) and the Android library `ocrrr_gui` |

## Local models

Keys are what you pass to `--model` and what `ocrrr-cli --list-models` prints.

| Key | Languages | Size | Hugging Face repo |
|---|---|---|---|
| `qota` | Korean, Japanese, Chinese (simplified and traditional), English | 27 MB | `atonlee/Qota-OCR` |
| `ppocrv5-korean` | Korean, English | 13 MB | `monkt/paddleocr-onnx` |
| `ppocrv5-chinese` | Chinese (simplified and traditional), Japanese, English | 84 MB | `monkt/paddleocr-onnx` |
| `ppocrv5-chinese-mobile` | Chinese (simplified and traditional), Japanese, English | 17 MB | `opticsWolf/rapidocr-ppocrv5-onnx` |
| `ppocrv4-japan` | Japanese, English | 10 MB | `cycloneboy/japan_PP-OCRv4_rec_infer` |
| `ppocrv5-english` | English | 8 MB | `monkt/paddleocr-onnx` |
| `ppocrv5-latin` | Latin-script languages (French, German, Spanish ...), English | 8 MB | `monkt/paddleocr-onnx` |
| `ppocrv5-cyrillic` | Cyrillic (Russian, Ukrainian ...) | 8 MB | `monkt/paddleocr-onnx` |
| `ppocrv5-arabic` | Arabic | 9 MB | `monkt/paddleocr-onnx` |
| `ppocrv5-greek` | Greek | 8 MB | `monkt/paddleocr-onnx` |
| `ppocrv5-thai` | Thai | 8 MB | `monkt/paddleocr-onnx` |
| `ppocrv5-devanagari` | Devanagari (Hindi, Marathi ...) | 9 MB | `monkt/paddleocr-onnx` |
| `ppocrv5-tamil` | Tamil | 9 MB | `monkt/paddleocr-onnx` |
| `ppocrv5-telugu` | Telugu | 9 MB | `monkt/paddleocr-onnx` |

Text detectors (used for non-prose pages; the first is the default):

| Key | Size | Hugging Face repo |
|---|---|---|
| `ppocrv5-det` | 88 MB | `monkt/paddleocr-onnx` |
| `ppocrv3-det-mobile` | 2.4 MB | `monkt/paddleocr-onnx` |
| `ppocrv5-det-mobile` | 4.8 MB | `opticsWolf/rapidocr-ppocrv5-onnx` |

Sizes are download sizes, rounded. `--lang` values: `auto ko ja zh zh-tw en latin cyrillic ar el th hi ta te`.

### How Auto and language detection work

`--model auto` (the default) maps the source language to a recognizer:

| Language | Auto model |
|---|---|
| Korean, Japanese | `qota` (its published Japanese F1 beats PP-OCRv5 server) |
| Chinese (simplified / traditional) | `ppocrv5-chinese` |
| English | `ppocrv5-english` |
| Latin / Cyrillic / Arabic / Greek / Thai | `ppocrv5-latin` / `-cyrillic` / `-arabic` / `-greek` / `-thai` |
| Hindi (Devanagari) / Tamil / Telugu | `ppocrv5-devanagari` / `-tamil` / `-telugu` |

When the language is `auto` too, ocrrr detects it from the first image of the job:

1. Up to a handful of line crops are cut from the page (ink rows for prose pages, detector boxes otherwise), spread evenly
   down the page and preferring wide lines.
2. Three probe recognizers read them: the Chinese model (which also covers Japanese and English), the Korean model and the
   Latin model. Each is downloaded on first use.
3. The probe with the best mean confidence wins and the script of its text decides the language (kana is Japanese, Hangul
   Korean, Han Chinese, Cyrillic, Greek ...; Latin text with accented letters is Latin, otherwise English).
4. If even the best probe is unsure, the other probes' garbled output is checked for hints of other scripts and those
   models are probed too.
5. The result is cached for the job. It is detected again only if the confidence on a later page collapses.

Picking a model yourself (`--model qota`, `--model hf:...`) skips all of this. You can check what ocrrr thinks a page is with
`ocrrr-cli --detect-language page.png`.

### Where models are stored

| Platform | Default folder |
|---|---|
| Windows | `%LOCALAPPDATA%\ocrrr\models` |
| macOS | `~/Library/Application Support/ocrrr/models` |
| Linux | `~/.local/share/ocrrr/models` |
| Android | the app's private files folder |

Override with the `OCRRR_MODELS_DIR` environment variable or `--models-dir`. Each model gets a folder with a `ready.json`
written only after all files downloaded and passed their sha256 check, so an interrupted download is retried, never half used.
Use a mirror with `OCRRR_HF_ENDPOINT`. Models can be installed ahead of time (for offline use) with
`ocrrr-cli --install-model <key>` or from the GUI's Models window, and removed there too.

### Custom Hugging Face models

```sh
ocrrr-cli ./pages --model hf:someone/their-ppocr-onnx
ocrrr-cli ./pages --model hf:someone/their-repo/folder/with/model
ocrrr-cli --install-model hf:someone/their-ppocr-onnx
```

The repository must contain an ONNX CTC recognizer plus a `dict.txt` (one character per line) or a
`preprocessor_config.json` with a `character_list`. Recognizers are fed 48-pixel-high line crops. A repository that only
holds GGUF weights is refused; ocrrr does not run llama.cpp models. In the GUI use Manage Custom Models or the Models
window.

## Usage

```sh
ocrrr-cli ./screenshots                              # local OCR, language detected
ocrrr-cli ./raws --lang ko --format txt              # Korean, plain text
ocrrr-cli ./scans --model gemini-3.1-flash-lite --api-key KEY --epub
ocrrr-cli ./screenshots --dry-run                    # show the chunk plan only
ocrrr-cli ./screenshots --chunks-only                # split without OCR
ocrrr-cli ./screenshots --cleanup-only --replace "\d+" "" --backup
ocrrr-cli --list-models                              # local and cloud models
ocrrr-cli --install-model ppocrv5-korean             # download a model now
ocrrr-cli --detect-language page.png                 # print the detected language
```

Inputs are image files or folders (not searched recursively). Supported extensions: png, jpg, jpeg, webp, gif, bmp.

### CLI reference

Run `ocrrr-cli --help` for the authoritative text.

| Option | Description | Default |
|---|---|---|
| `[INPUT]...` | Image files or folders of images | |
| `--output-dir <DIR>` (`--output_dir`) | Directory for `OCR Chunks` / `OCR Results` | current directory |
| `--job-name <NAME>` | Results go to `<output-dir>/OCR Results/<job-name>/` | name of the input folder |
| `--model <MODEL>` | `auto`, a local key, `hf:<owner/name>`, or a cloud model id | `auto` |
| `--lang <LANG>` | `auto`, `ko`, `ja`, `zh`, `zh-tw`, `en`, `latin`, `cyrillic`, `ar`, `el`, `th`, `hi`, `ta`, `te` | `auto` |
| `--no-detector` | Local engine: do not use the text detector | off |
| `--models-dir <DIR>` | Model folder (env `OCRRR_MODELS_DIR`) | per-user data dir |
| `--list-models` | List local models (state, size) and cloud models, then exit | |
| `--install-model <KEY\|hf:ID>` | Download a local model, then exit | |
| `--detect-language <IMAGE>` | Print the detected language of an image, then exit | |
| `--api-key <KEY>` | API key for cloud models (env `OCRRR_API_KEY` or the provider variable) | |
| `--credentials <FILE>` | Google service-account JSON for `google-cloud-vision` (or `GOOGLE_APPLICATION_CREDENTIALS`) | |
| `--base-url <URL>` | OpenAI-compatible base URL (blank = automatic route) | blank |
| `--lmstudio-url <URL>` | LM Studio base URL | `http://localhost:1234/v1` |
| `--ollama-url <URL>` | Ollama base URL | `http://localhost:11434/v1` |
| `--prompt <TEXT>` | System prompt override (cloud) | built-in |
| `--user-prompt <TEXT>` | User prompt override (cloud) | built-in |
| `--format <FMT>` | `html`, `txt`, `md`, `json` | `html` |
| `--batch-size <N>` | Parallel OCR request slots (worker threads) | `4` |
| `--api-call-delay <SECS>` | Seconds before filling the next request slot | `2` |
| `--temperature <T>` | Model temperature (cloud) | `0` |
| `--max-output-tokens <N>` | Max generated tokens per chunk (cloud) | `8192` |
| `--no-streaming` | Disable streaming for cloud calls | streaming on |
| `--thinking` | Send thinking / reasoning parameters where supported | off |
| `--gemini-thinking-level <LEVEL>` | `minimal`, `low`, `medium`, `high` | `minimal` |
| `--openai-thinking-effort <EFFORT>` | `none`, `low`, `medium`, `high`, `xhigh` | `none` |
| `--chunks-only` | Only split images into chunks; no OCR | off |
| `--use-chunks` | Use chunk PNGs from a previous `--chunks-only` run | off |
| `--dry-run` | Print the chunk plan and estimated API calls | off |
| `--no-resume` | Reprocess all images even if output exists | resume on |
| `--epub` | Export an EPUB after processing | off |
| `--skip-pinyin` | Skip romanized pinyin / pronunciation-only lines | off |
| `--skip-romanization` | Skip broader Latin-only romanization lines | off |
| `--cut-dedupe` | Fuzzy de-duplication of text repeated by chunk overlap | off |
| `--truncation-retries <N>` | Retries before re-chunking a truncated chunk | `2` |
| `--replace <PATTERN> <REPLACEMENT>` | Regex replace rule applied after OCR (repeatable) | |
| `--cleanup-file <FILE>` | Cleanup rules from JSON (a list of rules, or `{"replacements": [[pattern, repl], ...]}`) | |
| `--cleanup-only` | Skip OCR: apply the rules to existing result files | off |
| `--backup` | With `--cleanup-only`, keep originals as `*.bak` | off |
| `--json-events` | One JSON object per line on stdout | off |
| `-q`, `--quiet` | Only errors and the final summary | |
| `-v`, `--verbose` | More detail (repeatable) | |
| `-h`, `--help` / `-V`, `--version` | Help / version | |

Environment: `OCRRR_API_KEY`, `GEMINI_API_KEY`, `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `XAI_API_KEY`,
`GOOGLE_VISION_API_KEY`, `GOOGLE_APPLICATION_CREDENTIALS`, `OCRRR_MODELS_DIR`, `OCRRR_HF_ENDPOINT`.

Exit status: `0` everything processed (or skipped by resume), `1` one or more images failed or a fatal error, `2` invalid
arguments, `130` interrupted with Ctrl-C (progress is saved; run again to resume).

### Output layout

```
<output-dir>/OCR Chunks/<job-name>/<image>/chunk_0001.png     (--chunks-only)
<output-dir>/OCR Results/<job-name>/<image>.<format>
<output-dir>/OCR Results/<job-name>/progress.json
<output-dir>/OCR Results/<job-name>/<job-name>.epub            (--epub)
```

### Cloud providers

Pass a cloud model id to `--model` (see `ocrrr-cli --list-models` for the built-in list; any id the provider accepts works):

| Provider | Examples | Credentials |
|---|---|---|
| Google Cloud Vision | `google-cloud-vision` | API key or service-account JSON |
| Gemini | `gemini-3.1-flash-lite`, `gemini-2.5-pro` | `GEMINI_API_KEY` |
| OpenAI / compatible | `gpt-5`, `gpt-4o-mini`, `o3`, or anything with `--base-url` | `OPENAI_API_KEY` |
| Anthropic | `claude-sonnet-4-5`, `claude-haiku-4-5-20251001` | `ANTHROPIC_API_KEY` |
| xAI | `grok-4-fast`, `grok-3` | `XAI_API_KEY` |
| LM Studio | `lmstudio/default` | none (local server) |
| Ollama | `ollama/llama3.2-vision` | none (local server) |

### Configuration

The GUI stores its settings, profiles and (encrypted) API keys in `<config dir>/ocrrr/settings.json`, with the encryption
key in `settings.key` next to it. The config dir is `%APPDATA%` on Windows, `~/Library/Application Support` on macOS and
`~/.config` (or `$XDG_CONFIG_HOME`) on Linux. GUI-only state (window size, chunks-only switch) is in `gui.json` alongside.
Never commit or share these two files. The CLI does not read `settings.json`; it takes everything from flags and the
environment.

## Migrating from the Python 1.x version

- The Python app (`gui.py`, `ocr_pipeline.py`, PyInstaller `.exe`) and its Qt6 GUI are gone from the tree; version 1.x
  stays in git history (tag or browse commits before the rewrite).
- `python ocr_pipeline.py ...` becomes `ocrrr-cli ...`. The flags you used keep their names (`--api-key`, `--model`, `--format`,
  `--dry-run`, `--chunks-only`, `--use-chunks`, `--epub`, `--cut-dedupe`, `--replace`, `--cleanup-only`, ...), and the output layout
  (`OCR Results/<job>/`, `progress.json`) is unchanged, so existing jobs resume.
- **The default changed**: with no `--model`, 2.0 now OCRs locally and offline instead of calling Gemini. To keep using a
  cloud model, pass `--model <id>` and your key.
- The old plain `config.json` / `config.key` of 1.x is not imported. Re-enter your keys once (they are stored encrypted in the new
  settings file) or use environment variables.
- Qt6 and Python 3.10 are no longer needed. `pip install` and `venv` steps are obsolete.
- Smaller behaviour differences: a cancelled image writes nothing and is not marked complete (1.x wrote partial output);
  truncated chunks are re-split into 2-3 sub-chunks; an image whose chunks only partly succeeded is retried on the next run.
- New: local models, language auto-detect, detector, custom HF models, Android app, one binary per platform.

## Development

```sh
cargo test --workspace            # unit and integration tests, offline
OCRRR_LIVE=1 cargo test -p ocrrr-models --test live -- --nocapture   # also checks the registry against Hugging Face
OCRRR_LIVE=1 cargo test --workspace   # all live tests (need network; some download models)
cargo clippy --workspace
```

Cloud providers are tested against local mock servers; they have not been exercised against the live APIs in CI.

The GUI can render screenshots headlessly, which is how the images in this README were made:

```sh
ocrrr-gui --demo --dark --size 1100x700 --screenshot docs/screenshots/main-dark.png
ocrrr-gui --demo --open models --screenshot docs/screenshots/models.png
```

Flags: `--screenshot <png>`, `--demo`, `--open <models,results,compare,cleanup,preview,progress,custom>`, `--size WxH`,
`--dark` / `--light`. Demo and screenshot runs never read or write your real settings.

CI (`.github/workflows/ci.yml`) builds and tests the workspace; pushing a `v*` tag runs `.github/workflows/release.yml`, which
builds all platforms and publishes the GitHub release.

## License

MIT, see [LICENSE](LICENSE).

## Credits

- [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR) and the PP-OCRv5 / PP-OCRv4 / PP-OCRv3 models by Baidu (Apache-2.0).
- [monkt/paddleocr-onnx](https://huggingface.co/monkt/paddleocr-onnx): ONNX exports of the PP-OCRv5 recognizers and detectors.
- [atonlee/Qota-OCR](https://huggingface.co/atonlee/Qota-OCR): the Korean / Chinese / Japanese / English recognizer behind `qota`.
- [opticsWolf/rapidocr-ppocrv5-onnx](https://huggingface.co/opticsWolf/rapidocr-ppocrv5-onnx): mobile PP-OCRv5 recognizer and detector.
- [cycloneboy/japan_PP-OCRv4_rec_infer](https://huggingface.co/cycloneboy/japan_PP-OCRv4_rec_infer): PP-OCRv4 Japanese recognizer.
- [ONNX Runtime](https://onnxruntime.ai/) and the [`ort`](https://github.com/pykeio/ort) Rust bindings.
- [egui / eframe](https://github.com/emilk/egui) for the GUI.
- Each model keeps its own license; check the model repositories before redistributing them.

# RustViewer

A lightweight native image viewer for Windows 10 / 11 (x64), written in Rust.
One portable `RustViewer.exe` of about 7 MB. No installer, no Electron, no WebView, no telemetry.

**[Website](https://rustviewer.nolozy.com/)** · **[Download](https://github.com/nolozy/rustviewer/releases/latest)** · **[Feedback](https://rustviewer.nolozy.com/feedback?lang=en)** · [日本語](#日本語)

![RustViewer showing a photo with the details sidebar](docs/screenshot-en.webp)

## Features

- **Exact pixels**: 100% means one image pixel per screen pixel, drawn without color drift. Lanczos3 when zoomed out, smooth or nearest when zoomed in (up to 6400%).
- **Nothing on top of your image**: every control lives in the bottom dock and the sidebar.
- **Prefetch**: neighbouring images in the folder are decoded ahead, within a 128 MB budget.
- **Compare two images**: split view or side by side, with synced zoom and pan.
- **A memo for every image**, plus AI prompts (PNG text chunks) and EXIF, each copied with one click.
- **Color picker** with #HEX and RGB.
- **One-click updates** from GitHub Releases, checked with SHA-256.
- Japanese and English UI.

Formats: PNG, APNG, JPEG, WebP, GIF, AVIF, SVG, TIFF, BMP, ICO, TGA, PSD, and the previews embedded in camera RAW files
(CR2, CR3, NEF, ARW, DNG, RAF, ORF, RW2). HEIC / HEIF and JPEG XL open when the matching Windows image extension is installed.

## Install

Download the ZIP from [Releases](https://github.com/nolozy/rustviewer/releases/latest), extract it anywhere and run `RustViewer.exe`.
The exe is not code-signed, so SmartScreen may ask on the first launch: choose **More info**, then **Run anyway**.
The SHA-256 of each file is in the release notes.

What it sends: only a request to the GitHub API to look for a newer version when it starts (you can turn this off in the ••• menu),
and the download when you choose to update.

## 日本語

Windows 10 / 11（x64）用の軽い画像ビューアーです。約 7 MB の `RustViewer.exe` 1 つで動き、インストールは要りません。

- 100% 表示は物理ピクセル等倍。縮小は Lanczos3、拡大はスムーズ／ニアレスト（最大 6400%）
- 操作は下のドックと右のサイドバーだけ。画像の上には何も重ねません
- フォルダ内の先読み、2 枚比較、カラーピッカー、画像ごとのメモ、AI プロンプトと EXIF の表示
- GitHub Releases からのワンクリック更新（SHA-256 で照合）

[Releases](https://github.com/nolozy/rustviewer/releases/latest) から ZIP をダウンロードして展開し、`RustViewer.exe` を起動してください。
電子署名を付けていないため、初回に SmartScreen の警告が出ることがあります。「詳細情報」→「実行」で起動できます。

通信は、起動時に新しい版があるかを GitHub に問い合わせるとき（••• メニューでオフにできます）と、更新をダウンロードするときだけです。

不具合や要望は[フィードバックのページ](https://rustviewer.nolozy.com/feedback)から送れます。

## Build

You need Rust and [LLVM-MinGW](https://github.com/mstorsjo/llvm-mingw) (`winget install MartinStorsjo.LLVM-MinGW.UCRT`)
with the `x86_64-pc-windows-gnullvm` toolchain.

```powershell
. .\env.ps1            # cargo + LLVM-MinGW (dlltool / windres) on PATH
cargo test             # unit tests
cargo test -- --ignored  # live WinHTTP check against the latest GitHub release
.\build.ps1            # release build, copies RustViewer.exe here
```

`build.rs` compiles `assets/rustviewer.rc` (icon + VERSIONINFO) with windres.
`cargo run --release --example make_assets -- icon assets/icon.svg assets` regenerates the icons.

## Layout

| File | Role |
| --- | --- |
| `src/main.rs` | args (`--register`, `--unregister`, `--new-window`), single-instance forward, window setup |
| `src/app.rs` | UI: canvas, dock, ••• menu, sidebar (memo / details), color picker, 2-image compare, modals |
| `src/gl_canvas.rs` | bit-exact `GL_RGBA8` custom OpenGL renderer (0/256 color drift), split/side-by-side compare |
| `src/decode.rs` | file → premultiplied frames; EXIF orientation, ICC → sRGB, animation, SVG, RAW preview |
| `src/raw.rs` | pure-Rust camera RAW embedded JPEG extractor (CR2/CR3/NEF/ARW/DNG/RAF/ORF/RW2) |
| `src/image_cache.rs` | two-tier byte-budget LRU prefetch (128 MB: next image in full when it fits, compact previews otherwise), generation cancel |
| `src/resample.rs` | Lanczos3 (fast_image_resize) for exact-size fit rasters |
| `src/wic.rs` / `src/psd.rs` | Windows Imaging Component fallback (TIFF, AVIF, HEIC, JXL, RAW …), PSD composite |
| `src/metadata.rs` | EXIF, ICC description, PNG tEXt / zTXt / iTXt, JPEG comments |
| `src/formats.rs` | magic sniffing, zero-alloc Explorer-style natural sort, sibling scan |
| `src/single_instance.rs` | Named Pipe `\\.\pipe\RustViewer.SingleInstance.v1.<user>` with A/N ack |
| `src/win_assoc.rs` | HKCU file association + SHChangeNotify |
| `src/updater.rs` | WinHTTP release check, SHA-256, `.old` / `.new` swap with rollback |
| `src/storage.rs` | `workspace.json` (settings, recent files, per-image notes); merges changes from other windows under `workspace.lock`, keeps a damaged file as `workspace.broken-*.json` |
| `src/trace.rs` | opt-in startup trace (`RUSTVIEWER_TRACE=<file>`, `RUSTVIEWER_TRACE_EXIT=1`) & GPU verify (`RUSTVIEWER_VERIFY_EXACT=<file>`) |

## Release checklist

1. Bump `version` in `Cargo.toml`, `assets/rustviewer.rc` and `README.txt`; run `py tools/notices.py` if dependencies changed.
2. `.\build.ps1` (not plain `cargo build`: it keeps the local user name out of the exe). Zip `RustViewer.exe`, `README.txt`,
   `LICENSE` (as `LICENSE.txt`) and `THIRD-PARTY-NOTICES.txt` as `RustViewer-vX.Y.Z-win-x64.zip`.
3. The release notes must contain `EXE-SHA-256: <64 lowercase hex>` of the standalone `RustViewer.exe`
   (the updater refuses to update without it). Upload both the ZIP and `RustViewer.exe`.

## License

[MIT](LICENSE). Third-party licenses: [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).

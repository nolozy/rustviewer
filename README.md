# RustViewer

Lightweight native image viewer for Windows x64, written in Rust.

- Site: https://nolozy.github.io/rustviewer/ (tester preview, password protected)
- Downloads: [Releases](https://github.com/nolozy/rustviewer/releases/latest)

This repository hosts the website (GitHub Pages) and the release binaries used by the in-app updater.

## Going public later

1. `site-config.js`: set `passwordGateEnabled: false` and fill `publicDownloadUrl`.
2. `index.html`: remove `<meta name="robots" content="noindex, nofollow" />`.

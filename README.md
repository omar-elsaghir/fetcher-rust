# Fetcher

Fast desktop media downloader powered by **Rust**, **Tauri v2**, **yt-dlp**, and **FFmpeg**.

## Features

- **Multi-platform downloads:** YouTube, Instagram, Reddit, TikTok, and direct photo/carousel extraction.
- **Auto-bootstrapped tools:** Automatically downloads `yt-dlp` and `FFmpeg` (with retry & mirror fallback) on first launch.
- **Format & quality control:** 4K (2160p) down to 144p MP4/MKV, single-stream MP4, and MP3/M4A/FLAC/WAV audio extraction.
- **Interactive clip range slider:** Trim start and end timestamps with frame-accurate cuts.
- **Direct & Discord links:** Extract direct stream URLs or Discord-shareable links.
- **Queue & self-update:** Batch URL queue and one-click in-app updates from GitHub Releases.

## Development

Prerequisites: Node.js 20+, Rust (`rustup`), and Windows WebView2.

```powershell
npm install
npm run tauri dev
```

To build the release binary and NSIS installer:

```powershell
npm run tauri build
```

To run Rust unit tests:

```powershell
cd src-tauri
cargo test
```

## License & Credits

[MIT](LICENSE) — powered by [yt-dlp](https://github.com/yt-dlp/yt-dlp) (Unlicense) and [FFmpeg](https://ffmpeg.org/) (LGPL/GPL). Built for Windows (WebView2).

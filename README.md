# VibeSEA

VibeSEA is a desktop image and video browser built with Tauri 2, Rust, React, and TypeScript. Browse several folders and archives in one tree, resize thumbnails as you scroll, and open media in a fullscreen viewer.

[File formats](#supported-file-formats) · [HDR and exposure](#hdr-images-and-exposure) · [Codecs](#video-and-audio-codecs) · [Shortcuts](#keyboard-and-mouse-shortcuts) · [Build instructions](#build-from-source)

![VibeSEA showing two folder trees, ZIP archives, and a grid of 13 travel photos and two videos](docs/screenshots/library.webp)

## Quick start

On Windows 10 or 11 x64, extract the portable ZIP and keep `VibeSEA.exe` and `libmpv-2.dll` together. Launch `VibeSEA.exe`, then choose **Open Folder** or drop folders and archives onto the sidebar. The app uses WebView2 and requires no separate `ffmpeg` or `ffprobe` executable.

Opening an image or video from your file manager starts a separate viewer window. VibeSEA loads the containing folder in the background and hides the tree. Use the on-screen arrows to browse neighboring files without changing your main workspace.

### Browsing and playback

- **Grid** — Sort by name, date, size, or type. Fit images inside tiles or crop them to fill each tile. Choose single-click or double-click opening. Drag files to another app or copy them to Explorer.
- **Images** — Zoom around the pointer, pan, rotate, or check transparency against a checkerboard. The viewer prioritizes the current image and cancels stale work when you navigate away.
- **Video** — Floating controls hide when idle. On Windows, the native poster generator samples frames at 15%, 35%, and 60%, filters out very dark or bright frames, and favors the one with the most detail.
- **Resume** — VibeSEA stores playback positions in `playback.json` by filename, so moving a video preserves its position. Files with identical names share a position. Resume starts after 10 seconds and clears once you reach 95% of the video.
- **Preferences** — Choose English or Simplified Chinese, a light or dark theme, and whether to reopen your workspace at launch. Use **Clear thumbnail cache** in Settings to remove saved previews.

### File manager integration

On Windows, open **Settings → System integration** to register image and video associations or enable **View with VibeSEA** for folders and archives. On Windows 11, look under **Show more options** in Explorer. On macOS, use Finder’s **Get Info → Open with → Change All**. Linux uses `xdg-mime`.

## Supported file formats

The browser recognizes these extensions case-insensitively. A video extension identifies the container. For example, two `.mkv` files can contain different video and audio codecs and require different players.

| Category | Extensions | Handling |
| --- | --- | --- |
| JPEG | `.jpg`, `.jpeg`, `.jfif`, `.pjpeg`, `.pjp` | Thumbnails respect EXIF orientation |
| Web images and animation | `.png`, `.apng`, `.gif`, `.webp`, `.avif`, `.svg` | The system webview displays the original, including animation where supported |
| Bitmaps and icons | `.bmp`, `.ico` | System webview |
| Radiance HDR | `.hdr`, `.rgbe` | RGBE images with adjustable exposure, including images inside archives |
| OpenEXR | `.exr` | First supported non-deep RGB or RGBA layer, with transparency and exposure controls |
| TIFF and HEIF | `.tif`, `.tiff`, `.heic`, `.heif` | In-memory JPEG previews, up to 2,560 pixels on the long edge in the viewer. No disk thumbnail cache for these formats |
| Video, webview first | `.mp4`, `.m4v`, `.webm`, `.ogv`, `.mov`, `.mkv` | Windows can switch to libmpv if playback fails or stalls during startup |
| Video, native player first | `.avi`, `.wmv`, `.flv`, `.mpg`, `.mpeg`, `.3gp`, `.rm`, `.rmvb` | Built-in playback requires the Windows libmpv backend |
| External subtitles | `.vtt`, `.srt`, `.ass`, `.ssa` | Place beside the video, e.g. `film.mkv` with `film.srt` or `film.zh.ass` |
| Archives and comics | `.zip`, `.rar`, `.7z`, `.cbz`, `.cbr`, `.cb7` | Browse like folders, with password prompts for encrypted ZIP, RAR, and 7z archives |
| Tar archives | `.tar`, `.tar.gz`, `.tgz`, `.tar.xz`, `.txz`, `.tar.bz2`, `.tbz2` | Browse like folders |

**Image previews.** VibeSEA tries Rust’s `image` library first. HEIC, HEIF, and some TIFF variants rely on the Windows libmpv fallback, which requires a file outside an archive. Support varies by file.

**Archive limits.** VibeSEA reads individual entries into memory, with a 512 MiB limit per entry. Extract videos before playing them and extract any entry before dragging it to another app.

**Saved passwords.** VibeSEA automatically saves archive passwords as **plain text** in `passwords.json` and matches archives by lowercase filename and file size. On Windows the file is at `%APPDATA%\com.vibesea.app\passwords.json`.

## HDR images and exposure

Open a Radiance or OpenEXR image and drag **Exposure** at the bottom of the viewer. Move left to reveal bright details or right to lift shadows. The slider runs from **−10 to +10 EV** in 0.1 EV steps. Each extra stop doubles the linear light level. For example, −2 EV reduces it to one quarter.

![Ocean Sunset.hdr at 100% zoom with exposure set to −1.0 EV to reveal detail in the sunset](docs/screenshots/hdr-exposure.webp)

- Press `[` or `]` to adjust exposure by half a stop. Double-click the slider or select the reset button to return to **0 EV**.
- Exposure resets when you switch images. Grid thumbnails always use 0 EV. **Copy image** in the viewer copies the tone-mapped preview at the current exposure. The original file stays unchanged.
- VibeSEA decodes once into memory, adjusts exposure in linear RGB, then applies a Reinhard curve and converts to sRGB. The result is an **SDR preview**. The exposure control applies only to RGBE and EXR files. Native HDR monitor output is currently unsupported.

For large files, the viewer keeps a floating-point preview up to 4,096 pixels on the long edge and about 8.4 megapixels. The information bar shows the original dimensions. The decoder accepts up to 512 MiB of decoded RGB or RGBA float data per image. Deep EXR, arbitrary channel layouts, and layer selection are unsupported.

## Video and audio codecs

Open a video to play it in the viewer. Move the pointer to reveal the floating controls. Use the on-screen arrows to switch files or the keyboard arrows to seek 10 seconds.

![A mountain time-lapse paused at four seconds with the timeline, volume, and fullscreen controls over the video](docs/screenshots/video-player.webp)

These are selected decoders reported by libmpv `v0.41.0-920-gdd5d17d32` in the VibeSEA 0.12.0 Windows x64 portable release. Playback depends on the container, stream profile, and decoder build.

| Stream | Decoder families |
| --- | --- |
| Video | H.264/AVC, H.265/HEVC, H.266/VVC, AV1, VP8, VP9, Theora |
| MPEG and legacy video | MPEG-1, MPEG-2, MPEG-4 Part 2, H.263, VC-1, WMV 7–9, RealVideo 1–4, Sorenson Spark, VP6 |
| Camera and editing video | Motion JPEG, DV, Apple ProRes, DNxHD |
| Audio | AAC, MP2, MP3, Opus, Vorbis, AC-3, E-AC-3, DTS, TrueHD, WMA, RealAudio Cook, AMR-NB, AMR-WB |
| Lossless and uncompressed audio | FLAC, ALAC, WMA Lossless, PCM |

Audio codecs apply to tracks inside videos. With **Show all files** enabled, VibeSEA opens standalone audio files in the system default app.

On **macOS and Linux**, video playback depends on the platform webview and installed codecs. The embedded libmpv player and native frame extraction are currently Windows-only. Use **Open in system player** if a local video cannot play in the viewer.

## Keyboard and mouse shortcuts

Use **Cmd** in place of **Ctrl** on macOS.

| Context | Shortcut | Action |
| --- | --- | --- |
| Browser | `Ctrl+O` / `Ctrl+,` | Open a folder / open settings |
| Browser | `F5` or `Ctrl+R` | Refresh the current folder |
| Grid | `Ctrl` + mouse wheel | Resize thumbnails |
| Image | `←` / `→` | Previous / next file |
| Image | Mouse wheel or `+` / `-` | Zoom in or out |
| Image | `0` / `1` | Fit to window / actual size |
| Image | `R` / `Shift+R` | Rotate clockwise / counterclockwise |
| HDR image | `[` / `]` | Decrease / increase exposure by 0.5 EV |
| HDR image | Double-click the exposure slider | Reset to 0 EV |
| Video | `Space` | Play, pause, or replay after the end |
| Video | `←` / `→` | Seek backward / forward 10 seconds |
| Viewer | `F` or `Alt+Enter` | Toggle fullscreen |
| Viewer | `Esc` | Exit fullscreen or, when windowed, stop playback and close the viewer |

## Build from source

Run commands from the repository root. Install Node.js with npm, stable Rust with Cargo, and the [Tauri 2 prerequisites for your platform](https://v2.tauri.app/start/prerequisites/). The Windows build uses Node.js 22, npm 10, and the Rust MSVC toolchain.

### Windows x64

1. Install Microsoft C++ Build Tools with **Desktop development with C++**, a Windows SDK, and the WebView2 Runtime. Use the `x86_64-pc-windows-msvc` Rust toolchain.
2. Get `libmpv-2.dll` from the VibeSEA portable package or extract it from an [x64 libmpv development archive](https://sourceforge.net/projects/mpv-player-windows/files/libmpv/) named `mpv-dev-x86_64-*.7z`. Place the DLL at `src-tauri/libmpv/libmpv-2.dll`. This directory is excluded from Git.
3. Create `src-tauri/tauri.windows.conf.json` with the following resource mapping. It places the DLL beside the executable for development, portable builds, and installers. The default resource layout keeps it in a subfolder outside the player's search paths.

```json
{
  "bundle": {
    "resources": {
      "libmpv/libmpv-2.dll": "libmpv-2.dll"
    }
  }
}
```

Install dependencies from the lockfile. For development, run `npm run dev` to start the desktop app with live reload.

```powershell
npm ci
npm run dev
```

To build a release, run the following command from a separate terminal or after stopping the development app.

```powershell
npm run build
```

The Tauri build type-checks the frontend, builds it with Vite, and embeds it in the Rust executable. A direct `cargo build --release` skips the frontend build and can leave the app trying to connect to the development server on port 5173.

| Output | Path |
| --- | --- |
| Windows executable | `src-tauri/target/release/vibesea.exe` |
| NSIS installer | `src-tauri/target/release/bundle/nsis/` |
| MSI installer | `src-tauri/target/release/bundle/msi/` |

For a **portable ZIP**, use `npm run build -- --no-bundle` to skip installers, or reuse the release build above. Package the executable and DLL together in PowerShell.

```powershell
Compress-Archive -LiteralPath @(
  'src-tauri/target/release/vibesea.exe'
  'src-tauri/target/release/libmpv-2.dll'
) -DestinationPath 'VibeSEA-win-x64-portable.zip'
```

### macOS and Linux

Install Xcode Command Line Tools on macOS, or your distribution’s Tauri dependencies including WebKitGTK 4.1 on Linux. The shared Tauri configuration references the Windows DLL. Clear that resource list for these targets using the [Tauri CLI configuration override](https://v2.tauri.app/reference/cli/).

```sh
npm ci
npm run dev -- --config '{"bundle":{"resources":[]}}'
# After stopping the development app, build a release.
npm run build -- --config '{"bundle":{"resources":[]}}'
```

Release bundles go to `src-tauri/target/release/bundle/`. For a frontend-only check on any platform, run `npm run typecheck` or `npm run build:web`. File access and playback commands require the Tauri desktop runtime.

## Screenshot credits

The screenshots show VibeSEA on Windows with a sample library. The photos come from [Unsplash](https://unsplash.com/license). The video clips are [Taryn Elliott’s beach footage](https://www.pexels.com/video/aerial-footage-of-a-beach-7618009/) and [Giuseppe Paoletti’s mountain time-lapse](https://www.pexels.com/video/time-lapse-of-moving-clouds-over-a-mountain-peak-12359608/). The HDR panorama is [The Sky Is On Fire by Greg Zaal](https://polyhaven.com/a/the_sky_is_on_fire).

## License

VibeSEA source code is available under the [MIT License](LICENSE). Third-party libraries and binaries, including libmpv, have their own licenses.

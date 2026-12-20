# EchoFS

[![Rust](https://img.shields.io/badge/rust-1.90%2B-orange.svg)](https://www.rust-lang.org/)
[![License](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)

[中文文档](README_cn.md)

**Share, stream, mount — one binary does it all.**

EchoFS is a lightweight HTTP file server written in Rust: it turns any directory into a tiny site with a modern web UI — preview media on the fly, share files via copyable links and QR codes — and exposes the same directory over read-write WebDAV, so you can mount it as a network drive in Finder, Explorer, or your phone's file manager.

## Features

- **Single Binary** — Tiny footprint, zero runtime dependencies, blazing-fast startup
- **Cross-Platform** — Pre-built binaries for Linux (AMD64/ARM64), macOS (Intel/Apple Silicon), Windows (AMD64); identical experience everywhere
- **Use Cases** — File sharing across teams and friends; seamless PC / phone / tablet interconnection; lightweight NAS for managing files and streaming movies on the big screen
- **Web UI** — Built-in modern responsive web UI with breadcrumb navigation, list/grid views, and sortable columns. Preview images (gallery mode with swipe/keyboard navigation), play audio and video in the browser; video supports a YouTube/Bilibili-style long-press for 3× speed playback. Share files via copyable links or QR codes. Manage files directly in the browser (upload, new folder, rename, delete, move, and more). Three distinctive themes to swap between, each with light/dark mode
- **Desktop GUI** *(optional)* — A native control panel (egui) to configure and run the server without the command line: pick a directory, set port/bind, toggle options, start/stop, watch a live access log, and copy/open/QR-share the LAN addresses. Bilingual UI (English / 中文) that auto-detects your system language. Opt-in at build time with `--features gui`; see [Desktop GUI](#desktop-gui)
- **WebDAV (Read-Write)** — Mount as a network drive in Finder / Explorer / Nautilus; supports upload, delete, copy, move, mkdir; optional Basic Auth via `--webdav-user` / `--webdav-pass`; disable with `--no-webdav`
- **Web UI Auth** — By default the browser UI is open even when WebDAV auth is on. Set `--webui-auth` (with `--webdav-user`) to gate browser GET/HEAD access (file downloads, directory listings) behind the same Basic Auth credentials as WebDAV
- **HTTP Range** — Video seeking and resumable downloads via HTTP 206
- **Folder ZIP Download** — Grab an entire directory as one ZIP from the web UI (a folder's "⋯" menu → Download ZIP) or via `GET /{dir}/?download=zip`. Archives are streamed while being compressed — no temp files, constant memory, first bytes arrive immediately; already-compressed media (photos, video, audio) is stored verbatim to save CPU; honors hidden-file rules, `--max-depth`, and `--speed-limit`
- **Security** — Path traversal protection; hidden files (`.env`, `.git`, etc.) blocked by default; depth limiting via `--max-depth`; CORS off by default; served HTML/SVG forced to download and sandboxed so shared content can never run script on the server's origin; capped uploads via `--max-upload-size`
- **Uploads** — Streamed straight to disk in constant memory and published atomically, so a failed or over-limit upload never leaves a truncated file behind
- **Speed Limiting** — Throttle per-request download speed with `--speed-limit`
- **Access Logging** — Log to stdout, file, or disable entirely

## Quick Start

### Download Pre-built Binaries

You can download pre-built binaries directly from [GitHub Releases](https://github.com/dengsgo/echofs/releases):

| Platform | Architecture | Default (CLI) | Desktop GUI |
|----------|-------------|---------------|-------------|
| Linux | AMD64 (x86_64) | [echofs-linux-amd64.tar.gz](https://github.com/dengsgo/echofs/releases/latest/download/echofs-linux-amd64.tar.gz) | [echofs-linux-amd64-gui.tar.gz](https://github.com/dengsgo/echofs/releases/latest/download/echofs-linux-amd64-gui.tar.gz) |
| Linux | ARM64 | [echofs-linux-arm64.tar.gz](https://github.com/dengsgo/echofs/releases/latest/download/echofs-linux-arm64.tar.gz) | — |
| macOS | AMD64 (Intel) | [echofs-darwin-amd64.tar.gz](https://github.com/dengsgo/echofs/releases/latest/download/echofs-darwin-amd64.tar.gz) | **[EchoFS-darwin-amd64.dmg](https://github.com/dengsgo/echofs/releases/latest/download/EchoFS-darwin-amd64.dmg)** · [binary](https://github.com/dengsgo/echofs/releases/latest/download/echofs-darwin-amd64-gui.tar.gz) |
| macOS | ARM64 (Apple Silicon) | [echofs-darwin-arm64.tar.gz](https://github.com/dengsgo/echofs/releases/latest/download/echofs-darwin-arm64.tar.gz) | **[EchoFS-darwin-arm64.dmg](https://github.com/dengsgo/echofs/releases/latest/download/EchoFS-darwin-arm64.dmg)** · [binary](https://github.com/dengsgo/echofs/releases/latest/download/echofs-darwin-arm64-gui.tar.gz) |
| Windows | AMD64 (x86_64) | [echofs-windows-amd64.zip](https://github.com/dengsgo/echofs/releases/latest/download/echofs-windows-amd64.zip) | [echofs-windows-amd64-gui.zip](https://github.com/dengsgo/echofs/releases/latest/download/echofs-windows-amd64-gui.zip) |

The **Default (CLI)** builds are the lean, zero-runtime-dependency file server. The **Desktop GUI** builds add the native [control panel](#desktop-gui) — same file server, plus a `--gui` window. On macOS the GUI comes as a `.dmg` (`.app` bundle) or a standalone `binary`; pick the one matching your chip. Linux ARM64 ships CLI-only.

> **macOS users:** download the **`.dmg`** for your chip — **[Intel](https://github.com/dengsgo/echofs/releases/latest/download/EchoFS-darwin-amd64.dmg)** or **[Apple Silicon](https://github.com/dengsgo/echofs/releases/latest/download/EchoFS-darwin-arm64.dmg)** — then drag `EchoFS.app` to Applications. See [Desktop GUI → macOS app](#macos-app-bundle) for the Gatekeeper first-launch note.

**Quick install (Linux/macOS):**
```bash
# Download and extract (replace with your platform)
curl -LO https://github.com/dengsgo/echofs/releases/latest/download/echofs-linux-amd64.tar.gz
tar xzf echofs-linux-amd64.tar.gz
sudo mv echofs /usr/local/bin/
```

### Build from Source

If you prefer to build from source:

#### Prerequisites

- [Rust](https://www.rust-lang.org/tools/install) 1.90 or later

#### Build

```bash
git clone https://github.com/dengsgo/echofs.git
cd echofs
cargo build --release
```

The binary is at `./target/release/echofs`.

To include the optional [desktop GUI](#desktop-gui), build with the `gui` feature:

```bash
cargo build --release --features gui
```

### Run

```bash
# Serve current directory on port 8080
./target/release/echofs

# Serve a specific directory on a custom port
./target/release/echofs --root /path/to/files --port 9000

# Auto-open browser
./target/release/echofs --open
```

## Usage

```
Usage: echofs [OPTIONS]

Options:
  -r, --root <ROOT>  Root directory to serve [default: .]
  -p, --port <PORT>  Port to listen on [default: 8080]
  -b, --bind <BIND>  Bind address [default: 0.0.0.0]
  -o, --open         Open browser automatically
  -H, --show-hidden  Show hidden files and directories (names starting with '.')
  -d, --max-depth <MAX_DEPTH>  Maximum directory depth for browsing (-1 for unlimited) [default: -1]
  -s, --speed-limit <SPEED_LIMIT>  Speed limit per request, e.g. 500k, 1m, 10m [default: unlimited]
      --no-webdav    Disable WebDAV access [default: enabled]
      --webdav-user <WEBDAV_USER>  WebDAV username (enables Basic Auth for WebDAV access; does not affect web UI)
      --webdav-pass <WEBDAV_PASS>  WebDAV password (used with --webdav-user)
      --webui-auth   Require the same WebDAV Basic Auth for browser access (file downloads and directory listings). Requires --webdav-user to be set [default: off]
      --cors         Allow cross-origin requests (permissive Access-Control-* headers). Off by default: enabling lets any web page script uploads/deletes against the server [default: off]
      --max-upload-size <MAX_UPLOAD_SIZE>  Reject a single upload larger than this, e.g. 100m, 2g [default: unlimited]
  -l, --log <LOG>    Access log output: "stdout", "off", or a file path [default: stdout]
      --gui          Launch the desktop GUI control panel (gui builds only; also auto-opens when run with no arguments)
  -h, --help         Print help
```

> The `--gui` option is only present in binaries built with `--features gui`.

### Examples

```bash
# Share your Downloads folder on port 3000
echofs -r ~/Downloads -p 3000

# Bind to localhost only (no LAN access)
echofs -b 127.0.0.1

# Show hidden files (e.g., .env, .git)
echofs --show-hidden

# Limit browsing to root directory only
echofs -d 0

# Limit download speed to 1MB/s per request
echofs -s 1m

# Log to file / disable logging
echofs --log /var/log/echofs.log
echofs --log off

# Disable WebDAV
echofs --no-webdav

# Require WebDAV authentication (does not affect browser access)
echofs --webdav-user admin --webdav-pass secret

# Also require login for the browser web UI (file downloads + listings)
echofs --webdav-user admin --webdav-pass secret --webui-auth

# Cap a single upload at 2 GB
echofs --max-upload-size 2g

# Allow a cross-origin API client (only if you really need it — see Security)
echofs --cors
```

> IPv6 bind addresses work as written — `--bind ::1` and `--bind fe80::1` are
> accepted and bracketed internally.

#### WebDAV

WebDAV is enabled by default with full read-write support. Mount the served directory as a network drive:

- **macOS Finder**: Go → Connect to Server (⌘K) → `http://localhost:8080`
- **Windows Explorer**: Map Network Drive → `\\localhost@8080\`
- **Linux Nautilus**: Connect to Server → `dav://localhost:8080`

When `--webdav-user` and `--webdav-pass` are set, all WebDAV operations (browsing, uploading, deleting, etc.) require Basic Auth. **The web UI file management features (upload/rename/delete) share the same credentials** — users will be prompted to log in when performing these operations.

By default the browser web UI stays open even when WebDAV auth is configured. Pass `--webui-auth` (along with `--webdav-user`) to also gate plain browser access — directory listings and file downloads (GET/HEAD) — behind the same Basic Auth credentials. WebDAV methods themselves remain handled by their own auth checks. `OPTIONS` preflight is always allowed through so CORS still works.

Supported WebDAV methods: `PROPFIND`, `OPTIONS`, `LOCK`, `UNLOCK`, `PUT`, `DELETE`, `MKCOL`, `COPY`, `MOVE`, `PROPPATCH`.

When binding to `0.0.0.0`, the console shows all reachable LAN addresses.

## Desktop GUI

EchoFS ships an **optional** native desktop control panel (built with [egui](https://github.com/emilk/egui)) for people who'd rather not use the command line. It's a build-time opt-in, so the default binary stays a lean, zero-runtime-dependency CLI.

Grab a prebuilt **Desktop GUI** binary from the [download table](#download-pre-built-binaries) above, or build it yourself:

### Build & run

```bash
# Build with the GUI feature
cargo build --release --features gui

# Launch the control panel
./target/release/echofs --gui
```

In a GUI-enabled build, running `echofs` with **no arguments** (e.g. double-clicking the binary) also opens the GUI automatically. Passing any argument (`-r`, `-p`, …) runs headless exactly as before — so scripts, services, and the classic CLI workflow are unaffected.

### What it does

- **Configure visually** — pick the root directory with a native folder picker; set bind address, port, max depth, and speed limit; toggle hidden files, WebDAV, and auto-open-browser; fill in WebDAV credentials; optionally require WebDAV login for the browser UI (enabled only when WebDAV is on)
- **Start / stop** the server with a status indicator; configuration fields lock while running and a bind failure (e.g. port in use) is reported inline instead of crashing
- **Share** — the LAN addresses the server is reachable on are listed live, each with **Copy**, **Open in browser**, and **QR code** buttons
- **Live access log** — requests stream into a scrolling panel in real time
- **Bilingual UI** — English and 简体中文, auto-selected from your system language on launch and switchable any time from the language menu in the header

> The GUI feature pulls in `eframe`, `rfd`, and `qrcode`. These are compiled **only** when `--features gui` is set; the default build does not include them.

### macOS app bundle

On macOS the GUI is also distributed as a proper **`EchoFS.app`** inside a **`.dmg`**, built separately for **Intel** and **Apple Silicon**. Download the `.dmg` matching your chip from [Releases](https://github.com/dengsgo/echofs/releases/latest), open it, and drag `EchoFS.app` to **Applications**.

Because the app is only **ad-hoc signed** (not notarized with a paid Apple Developer ID), Gatekeeper warns on first launch. To open it the first time:

- **Right-click** `EchoFS.app` → **Open** → **Open**, or
- run `xattr -dr com.apple.quarantine /Applications/EchoFS.app` once.

Subsequent launches open normally. To build the bundle yourself:

```bash
./scripts/make-icon.sh          # regenerate committed icon assets from assets/icon.svg & icon-window.svg (optional)

# Single arch (→ target/macos/EchoFS.app, EchoFS-darwin-<arch>.dmg, echofs-darwin-<arch>-gui.tar.gz)
./scripts/make-macos-app.sh --dmg --target aarch64-apple-darwin   # Apple Silicon
./scripts/make-macos-app.sh --dmg --target x86_64-apple-darwin    # Intel

# Or omit --target for a universal (Intel + Apple Silicon) bundle
./scripts/make-macos-app.sh --dmg
```

## API

EchoFS provides a JSON API for directory listings. Add the `X-Requested-With: XMLHttpRequest` header to get JSON instead of HTML:

| Method | Path | Description |
|--------|------|-------------|
| `GET` `HEAD` | `/` `/{path}` | Directory → HTML or JSON (with XHR header), or streamed ZIP archive (with `?download=zip`); File → streamed content |
| `PROPFIND` | `/` `/{path}` | WebDAV metadata — `207 Multi-Status` XML (`Depth: 0` or `1`) |
| `OPTIONS` | `/` `/{path}` | WebDAV capability discovery |
| `PUT` | `/{path}` | Upload or overwrite a file (201 Created / 204 No Content; 413 if it exceeds `--max-upload-size`) |
| `DELETE` | `/{path}` | Delete a file or directory (204 No Content) |
| `MKCOL` | `/{path}` | Create a directory (201 Created) |
| `COPY` | `/{path}` | Copy a file/directory (`Destination` header required) |
| `MOVE` | `/{path}` | Move/rename a file/directory (`Destination` header required) |
| `PROPPATCH` | `/{path}` | Property update stub (207 Multi-Status) |
| `LOCK` `UNLOCK` | `/` `/{path}` | Lock management (compatibility stubs for Finder/Explorer) |

Every response carries `X-Content-Type-Options: nosniff`. Files whose type the browser would execute (`text/html`, `application/xhtml+xml`, `image/svg+xml`) additionally get `Content-Disposition: attachment` and `Content-Security-Policy: default-src 'none'; sandbox`, so a document dropped into the shared folder can never run script against the API. Images, audio, video and archives are served normally.

CORS is **off** by default: with permissive CORS on, any web page you visit could script `PUT`/`DELETE`/`MOVE` at a running server, and without `--webdav-user` nothing would stop it. The bundled web UI is same-origin and needs no CORS; pass `--cors` only for a genuinely cross-origin client.

Two destructive-operation guards apply: the served root itself cannot be deleted — `DELETE /` (or any path spelling that resolves onto the root) is refused with `403` — and `COPY`/`MOVE` are refused with `409 Conflict`, per RFC 4918, when the `Destination` is identical to or inside the source, is an ancestor of the source, or would replace an existing directory with a file. Destinations containing `.`/`..` segments are rejected with `400`; a case-only rename on case-insensitive filesystems (e.g. Windows) is handled as a plain rename.

<details>
<summary>JSON response example</summary>

```json
{
  "path": "/photos",
  "breadcrumbs": [
    { "name": "Home", "href": "/" },
    { "name": "photos", "href": "/photos" }
  ],
  "entries": [
    {
      "name": "sunset.jpg",
      "is_dir": false,
      "size": 2048000,
      "size_display": "2.0 MB",
      "created": "2025-01-15 10:30:00",
      "modified": "2025-01-15 10:30:00",
      "created_ts": 1736934600,
      "modified_ts": 1736934600,
      "icon": "image",
      "href": "/photos/sunset.jpg",
      "media_type": "image"
    }
  ],
  "webdav": true,
  "webdav_auth": false
}
```
</details>

## Project Structure

```
echofs/
├── Cargo.toml
├── src/
│   ├── lib.rs           Library crate root: re-exports all modules
│   ├── main.rs          Entry point: CLI parsing, GUI/headless dispatch, server startup
│   ├── cli.rs           Command-line argument definitions (clap derive)
│   ├── config.rs        ServerConfig: resolved startup config shared by CLI and GUI
│   ├── server.rs        Axum router, CORS middleware, TCP listener, graceful-shutdown ServerHandle
│   ├── handlers.rs      Route handlers: HTML pages, JSON API, file streaming, error dispatch
│   ├── logging.rs       Access log middleware (stdout, file, off, or broadcast channel for the GUI)
│   ├── netinfo.rs       LAN IP enumeration (UDP probe + getifaddrs)
│   ├── range.rs         HTTP Range request parsing and 206 response builder
│   ├── directory.rs     Async directory traversal, path safety, hidden file blocking
│   ├── template.rs      SPA assembler: concatenates HTML markup with embedded CSS/JS
│   ├── template.css     Embedded stylesheet (themes, layouts, modals, video preview)
│   ├── template.js      Embedded SPA logic (routing, file ops, native video preview, 3× boost gesture)
│   ├── mime_utils.rs    MIME type detection and file icon mapping
│   ├── error.rs         Unified error type with dual-mode responses (HTML/JSON)
│   ├── throttle.rs      Per-request speed limiting (token-bucket ThrottledRead wrapper)
│   ├── gui.rs           Optional egui desktop control panel (compiled only with --features gui)
│   ├── webdav.rs        WebDAV: PROPFIND/OPTIONS/PUT/DELETE/MKCOL/COPY/MOVE/PROPPATCH, auth, XML generation
│   └── zip_stream.rs    Folder ZIP download: recursive walk, archive streamed through an OS pipe
└── tests/
    └── integration_test.rs   Integration tests (router, API, file serving, security, server lifecycle)
```

## Testing

```bash
cargo test
```

215 tests covering each module's unit tests plus full HTTP routing via `tower::oneshot` and server lifecycle (real listener + graceful shutdown). Building with `--features gui` adds a few more, for 220.

## Disclaimer

**This is a 100% AI-written project.** Every line of code, documentation, and configuration in this repository was generated by AI.

The goal of this project is twofold: to build a tool that fulfills a personal need, and to explore the capabilities of AI-driven software development. This is also why the project is written in Rust — a language the author is not proficient in — to put AI coding ability to a real test.

## Contributing

Contributions are welcome, with one rule: **all submitted code must be AI-generated.**

This project is an experiment in AI-first development. Pull requests written by hand will not be accepted. We believe that in the era of AI, manual coding is inefficient and outdated, which goes against the purpose of this project.

When submitting a PR, please indicate the **AI tool and the specific model** used. For example:

- `AI Tool: Claude Code / claude-opus-4.6`
- `AI Tool: Cursor / gpt-4o`
- `AI Tool: GitHub Copilot / gemini-2.5-pro`

## License

This project is licensed under the [Apache License 2.0](LICENSE).

### Third-party notices

`src/qrcode.min.js` is a minified copy of [qrcode-generator](https://github.com/kazuhikoarase/qrcode-generator) 1.4.4, Copyright (c) 2009 Kazuhiko Arase, licensed under the MIT license. It is embedded verbatim into the served page and keeps its original header:

```
Copyright (c) 2009 Kazuhiko Arase

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

The word 'QR Code' is a registered trademark of DENSO WAVE INCORPORATED.

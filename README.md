<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/metis-logo-white-transparent.svg">
    <img src="assets/brand/metis-logo-black.svg" alt="metis" height="96">
  </picture>
</h1>

Your light private project management system

Metis is a local-first desktop task manager written in Rust with
[GPUI](https://gpui.rs) and
[gpui-component](https://github.com/longbridge/gpui-component). Everything is
stored in one SQLite file on your machine. Metis has no account, does no sync
and makes no network calls.

![Project in list view](docs/screenshots/project.png)

## Features

- Inbox, Today, Scheduled, Labels and more views, plus projects with sections
  and subprojects
- Tasks with subtasks, descriptions, priorities, due dates and times, labels,
  reminders, deadlines and attachments
- List and board views, drag and drop, multi-select and bulk edits
- Quick Add with natural language: `Pay rent friday 9am p2 #Home @bills`
- Quick Find (`Ctrl+K`), keyboard shortcuts (`F1`), and light and dark themes
- Productivity summary, and automatic JSON backups with restore

| Board | Task details |
|---|---|
| ![Board view](docs/screenshots/board.png) | ![Task details](docs/screenshots/details.png) |
| **Quick Add** | **Scheduled** |
| ![Quick Add](docs/screenshots/quick-add.png) | ![Scheduled view](docs/screenshots/scheduled.png) |

## Download

Each [release](https://github.com/honoratkablansi/metis/releases) has:

- `metis-<version>-setup-x86_64.exe`: Windows installer (Start menu and
  desktop shortcuts, uninstall from Settings > Apps)
- `metis-<version>-x86_64.exe`: Windows portable executable
- `metis-<version>-x86_64.AppImage`: Linux

```sh
chmod +x metis-*-x86_64.AppImage && ./metis-*-x86_64.AppImage
```

## Build from source

```sh
nix-shell --run 'cargo run --release'   # run
nix-shell --run 'cargo test'            # test
```

Without Nix you need a Rust toolchain plus the GPUI system libraries (Vulkan,
Wayland and/or X11, fontconfig, freetype). `shell.nix` lists them.

Data lives in `$XDG_DATA_HOME/metis/` (override with `METIS_DATA_DIR`).

## Third-party assets and code

- Icons: [Lucide](https://lucide.dev) (ISC), see `assets/icons/LICENSE`
- UI font: IBM Plex Sans (SIL OFL 1.1), see `assets/fonts/LICENSE-IBM-Plex.txt`
- UI widgets: gpui-component 0.5.1 (Apache-2.0)
- `vendor/xattr` is `xattr 0.2.3` (MIT/Apache-2.0) with a one-line patch so
  `gpui 0.2.2` builds against current `libc`

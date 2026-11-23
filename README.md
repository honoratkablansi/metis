# metis
Your light private project management system

Metis is a local-first desktop task manager written in Rust with
[GPUI](https://gpui.rs) and
[gpui-component](https://github.com/longbridge/gpui-component). Everything is
stored in one SQLite file on your machine. Metis has no account, does no sync
and makes no network calls. The one exception is `metis verify-proof`, which
reads from a public Midnight indexer when you check a notarization proof.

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

Each [release](https://github.com/honoratkablansi/metis/releases) has a Linux
`.AppImage` and a Windows `.exe`.

```sh
chmod +x metis-*-x86_64.AppImage && ./metis-*-x86_64.AppImage
```

## Build from source

```sh
nix-shell --run 'cargo run --release'   # run
nix-shell --run 'cargo test'            # test
```

Without Nix you need Rust 1.95 or newer, cmake and a C compiler (for the
Midnight crates' native code), plus the GPUI system libraries (Vulkan,
Wayland and/or X11, fontconfig, freetype). `shell.nix` lists them and pins
the Rust toolchain.

## Command line

```sh
metis import-planify <file>...   # import Planify backups
metis restore <file>             # replace all data with a backup
metis backup                     # write a backup now
metis verify-proof <file>        # check a .metis-proof.json notarization proof
```

`metis verify-proof` checks the proof file itself, then asks the public
Midnight indexer whether the commitment is on-chain and when. `--offline`
skips the indexer; `--indexer <url>` uses another one. It exits with 0 when
the proof is valid, 1 when it isn't, and 3 when the indexer couldn't be
asked. `metis --help` lists every command.

Data lives in `$XDG_DATA_HOME/metis/` (override with `METIS_DATA_DIR`).

## Developing Notarize

Notarize (opt-in, not in the app yet) is designed in
[docs/NOTARIZE.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/branches/feat/notarize-c-inprocess-prover/NOTARIZE.md). Its Midnight side lives in `midnight/`:
the notary contract (`midnight/contract`), a Node sidecar that Metis talks
to over stdin/stdout (`midnight/sidecar`), and a local devnet with test
wallets and an end-to-end test (`midnight/devnet`). NOTARIZE.md §9 ("What N2
does") explains how to run them.

## Third-party assets and code

- Icons: [Lucide](https://lucide.dev) (ISC), see `assets/icons/LICENSE`
- UI font: IBM Plex Sans (SIL OFL 1.1), see `assets/fonts/LICENSE-IBM-Plex.txt`
- UI widgets: gpui-component 0.5.1 (Apache-2.0)
- `vendor/xattr` is `xattr 0.2.3` (MIT/Apache-2.0) with a one-line patch so
  `gpui 0.2.2` builds against current `libc`

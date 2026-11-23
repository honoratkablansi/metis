# metis
Your light private project management system

Metis is a local-first desktop task manager written in Rust with
[GPUI](https://gpui.rs) and
[gpui-component](https://github.com/longbridge/gpui-component). Everything is
stored in one SQLite file on your machine. Metis has no account, does no sync
and makes no network calls, unless you enable Notarize (below). The other
exception is `metis verify-proof`, which reads from a public Midnight indexer
when you check a notarization proof.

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

## Notarize (optional)

Notarize proves that a task or project existed in a given form by a given
time, without publishing it. Metis takes a snapshot of the task, mixes in a
secret random salt and records only the resulting 32-byte fingerprint on
[Midnight](https://midnight.network), a public blockchain. Later you can
export a small proof file; anyone can check it with `metis verify-proof`.

It's off by default. Turn it on in **Preferences → Accounts → Midnight**.
Then use **Notarize…** in a task's menu (or a project's menu). The task's
details show a **Notarized** tile with the date and block, and **Export
proof…**.

**Requirements**

- [Node.js](https://nodejs.org) 22 or newer. Metis runs a small Node helper
  (the sidecar) that holds the wallet and builds the transactions.
- A Midnight proof server on this computer, in Docker (about 1.5 GiB RAM):
  ```sh
  docker run -d --name midnight-proof-server -p 127.0.0.1:6300:6300 \
    -v midnight-proof-cache:/var/cache/midnight \
    midnightntwrk/proof-server:9.0.2 midnight-proof-server -v
  ```
  On first use it downloads public parameters (tens of MB) from
  `srs.midnight.network`. With rootless Docker, containers sometimes have no
  outbound network, and proving then hangs and fails after several minutes.
  Fetch the files on the host instead and copy them into the volume:
  `docker cp <file> midnight-proof-server:/var/cache/midnight/zk-params/`
  (the file names are in the proof server's log).
- An OS keyring for the wallet seed: GNOME Keyring or KWallet (Secret
  Service) on Linux, Keychain on macOS, Credential Manager on Windows. Without
  one, Notarize refuses to start.
- Test tokens. Notarize uses the Preview test network by default. On the
  Midnight page, **Get test funds** copies your address and opens the faucet;
  then **Register for DUST**. DUST pays the fees and builds up over a few
  minutes.

**Privacy.** Only the fingerprint goes on-chain. The snapshot and its salt
stay in your database and its backups; without them the fingerprint says
nothing about the task. The time and the paying wallet address are public,
and all notarizations from one wallet can be linked to each other (not to
their content). A notarization proves that this exact content existed by
then, not who wrote it or that it's true. Keep your backups: losing them
loses the ability to make proofs. The wallet's recovery phrase is in
Preferences → Accounts → Midnight; it restores the wallet in Metis.

While Notarize is on, Metis talks to the Midnight node and indexer of the
chosen network and to the local proof server. Turn it off and it stops.

## Command line

```sh
metis import-planify <file>...   # import Planify backups
metis restore <file>             # replace all data with a backup
metis backup                     # write a backup now
metis verify-proof <file>        # check a .metis-proof.json notarization proof
metis notarize --task <id>       # notarize with the app's Notarize settings
```

`metis verify-proof` checks the proof file itself, then asks the public
Midnight indexer whether the commitment is on-chain and when. `--offline`
skips the indexer; `--indexer <url>` uses another one. It exits with 0 when
the proof is valid, 1 when it isn't, and 3 when the indexer couldn't be
asked. `metis --help` lists every command.

Data lives in `$XDG_DATA_HOME/metis/` (override with `METIS_DATA_DIR`).

## Developing Notarize

Notarize is designed in [docs/NOTARIZE.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/NOTARIZE.md). Its Midnight
side lives in `midnight/`: the notary contract (`midnight/contract`), the
Node sidecar that Metis talks to over stdin/stdout (`midnight/sidecar`), and
a local devnet with test wallets and end-to-end tests (`midnight/devnet`).
NOTARIZE.md §9 ("What N2 does", "What N3 does") explains how to run them.
In development Metis finds the sidecar at `midnight/sidecar/dist/main.js`
(`npm ci && npm run build` there); `METIS_SIDECAR` and `METIS_NODE` override
it and the `node` binary.

## Third-party assets and code

- Icons: [Lucide](https://lucide.dev) (ISC), see `assets/icons/LICENSE`
- UI font: IBM Plex Sans (SIL OFL 1.1), see `assets/fonts/LICENSE-IBM-Plex.txt`
- UI widgets: gpui-component 0.5.1 (Apache-2.0)
- `vendor/xattr` is `xattr 0.2.3` (MIT/Apache-2.0) with a one-line patch so
  `gpui 0.2.2` builds against current `libc`

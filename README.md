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
and makes no network calls, unless you enable Notarize (below). The other
exceptions are `metis verify-proof`, which reads from a public Midnight
indexer when you check a notarization proof, and **Check for Updates** in
About, which asks GitHub for the latest release when you press it.

![Project in list view, in the default Midnight Mono set](docs/screenshots/project.png)

## Features

- Inbox, Today, Scheduled, Labels and more views, plus projects with sections
  and subprojects
- Tasks with subtasks, descriptions, priorities, due dates and times, labels,
  reminders, deadlines and attachments
- List and board views, drag and drop, multi-select and bulk edits
- Quick Add with natural language: `Pay rent friday 9am p2 #Home @bills`
- Quick Find (`Ctrl+K`), keyboard shortcuts (`F1`), and light and dark themes
- Four icon and colour sets, three of them with isometric icons (see below)
- Productivity summary, and automatic JSON backups with restore

| Board | Task details |
|---|---|
| ![Board view](docs/screenshots/board.png) | ![Task details](docs/screenshots/details.png) |
| **Quick Add** | **Scheduled** |
| ![Quick Add](docs/screenshots/quick-add.png) | ![Scheduled view](docs/screenshots/scheduled.png) |

### Icon & Color Sets

Pick a set in **Preferences → Appearance** (`Ctrl+,`). Each set comes in
light and dark. The three Midnight sets take their colours from the
[Midnight brand](https://midnight.network/brand-hub): Midnight Black
`#0A0A0A`, White `#FFFFFF` and Blue `#0000FE`. Their isometric icons are
drawn in the same style as the Metis logo.

| Set | Colours | Icons |
|---|---|---|
| **Midnight Mono** (default) | Black, greys and white only, including priorities, labels and overdue dates | Isometric, solid |
| **Midnight Electric** | Black and white with Midnight blue | Isometric, line |
| **Midnight Dusk** | Blue-tinted night and day | Isometric, two-tone |
| **Classic** | Zed-style palettes and a choice of accent colour | Lucide |

![Icon & Color Set picker in Preferences → Appearance](docs/screenshots/appearance.png)

## Download

Each [release](https://github.com/honoratkablansi/metis/releases) has:

- `metis-<version>-setup-x86_64.exe`: Windows installer (Start menu and
  desktop shortcuts, uninstall from Settings > Apps)
- `metis-<version>-x86_64.exe`: Windows portable executable
- `metis-<version>-x86_64.AppImage`: Linux

```sh
chmod +x metis-*-x86_64.AppImage && ./metis-*-x86_64.AppImage
```

**Updating.** In Metis, open **About Metis** (application menu) and press
**Check for Updates**. If you installed with the Windows setup, **Update and
Restart** downloads the new setup, checks it against the SHA-256 checksum
GitHub publishes for it, closes Metis, installs over your copy (same folder,
shortcuts and install mode) and starts Metis again. Your tasks stay in
`%APPDATA%\metis`. Running a newer setup by hand does the same; its wizard
says it will update and names both versions. The portable `.exe` and the
AppImage get a link to the release page instead. Metis never checks on its
own.

Each release's description lists what it adds. The same notes are in
[CHANGELOG.md](CHANGELOG.md).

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
Then use **Notarize…** in a task's menu (or a project's menu). Notarized
tasks carry a violet **Notarized** chip in list and board views, and the
task's details show a **Notarized** tile with the date and block, and **Export
proof…**.

Metis builds, proves and sends the transaction itself, in the app. It needs
no Node.js, no proof server and no Docker.

**Requirements**

- An OS keyring for the wallet seed: GNOME Keyring or KWallet (Secret
  Service) on Linux, Keychain on macOS, Credential Manager on Windows. Without
  one, Notarize refuses to start.
- An internet connection the first time you notarize. Metis downloads the
  zero-knowledge parameters it proves with (about 33 MB) from
  `srs.midnight.network`, checks them against pinned hashes, and keeps them
  in `~/.cache/midnight/zk-params` (or `$XDG_CACHE_HOME/midnight/zk-params`,
  or `$MIDNIGHT_PP`). Later notarizations use that folder. If the download
  fails, Metis says so and sends nothing; you can also copy the files into
  that folder by hand.
- Test tokens with DUST. Notarize uses the Preview test network by default,
  with a shared notary contract built in, so there's nothing to set up:
  1. On the Midnight page, **Get test funds** copies your address and opens
     the faucet in your browser. The faucet asks you to solve a captcha, so
     this step can't be automated.
  2. Once the tNIGHT shows on the Midnight page (a minute or so), press
     **Register for DUST**. DUST pays the fees and is generated by registered
     NIGHT. The first registration pays its own fee from the DUST the NIGHT
     has made so far; right after funding it may say to try again in a
     minute or two.
  3. Wait a few minutes for DUST to build up, then notarize. The first sync
     on Preview takes about a minute (Metis replays the network's DUST
     history once and keeps the result); later ones take seconds.

**Privacy.** Only the fingerprint goes on-chain. The snapshot and its salt
stay in your database and its backups; without them the fingerprint says
nothing about the task. The time and the paying wallet address are public,
and all notarizations from one wallet can be linked to each other (not to
their content). A notarization proves that this exact content existed by
then, not who wrote it or that it's true. Keep your backups: losing them
loses the ability to make proofs. The wallet's recovery phrase is in
Preferences → Accounts → Midnight; it restores the wallet in Metis.
Metis keeps the wallet's chain state (its DUST and NIGHT outputs, no seed)
in the data dir, under `midnight/<network>/`, so it doesn't replay the chain
on every start; that file links your DUST to your address, so keep it as
private as the database.

While Notarize is on, Metis talks to the Midnight node and indexer of the
chosen network (and once to `srs.midnight.network` for the parameters). Turn
it off and it stops.

## Teams (optional)

Share a project with a team: **Project ⋮ → Share with Team**. Members
commit to tasks, post status updates, comments and encrypted attachments;
leads follow everything in **Activity**. Nothing is shared until you set
up a team identity (Preferences → Accounts → Teams) and share a project.

- **Private.** Every update is signed by its author and end-to-end
  encrypted with the team key; a removed member doesn't get the next key.
  Updates that can't be verified are counted, never shown.
- **Where updates travel.** A folder your team already shares (each
  person writes only their own files, all encrypted), or a relay:
  `metis relay --data <dir>` behind HTTPS. The relay stores ciphertext and
  can't read it.
- **Your keys.** The recovery phrase (shown once) replaces a stolen key:
  updates signed with the old key after your last real one are refused.
  Keep it offline.
- **On Midnight (optional, needs Notarize).** The leads (up to 7) and a
  hash of the team's rules go in a team contract. Changing the rules,
  adding or removing a lead and pruning old updates need every lead's
  approval on-chain; a lead inactive for the policy's period can be
  removed after a notice period they can cancel by acting. Members can be
  listed on-chain instead of signed in by a lead. The policy's fee payer
  anchors update ids in batches, so updates get a block time nobody can
  rewrite. Only hashes and ids are public.

Team contract prover keys (151 MB) aren't in the repository: Metis
downloads each on first use and checks it against the hashes in
`midnight/team/managed/team/keys/provers.sha256`
(`METIS_TEAM_KEYS_DIR` points at a local copy). The design is in
[docs/TEAMS.md](docs/TEAMS.md).

## Command line

```sh
metis import <file>...           # import another app's backups
metis restore <file>             # replace all data with a backup
metis backup                     # write a backup now
metis verify-proof <file>        # check a .metis-proof.json notarization proof
metis notarize --task <id>       # notarize with the app's Notarize settings
metis notarize --register-dust   # register the Notarize wallet's NIGHT for DUST
metis notarize --deploy          # deploy a notary contract (local devnet; see --help)
metis team …                     # teams: identity, create, invite, join, sync, commit, comment…
metis relay --data <dir>         # run a team relay
```

`metis verify-proof` checks the proof file itself, then asks the public
Midnight indexer whether the commitment is on-chain and when. `--offline`
skips the indexer; `--indexer <url>` uses another one. It exits with 0 when
the proof is valid, 1 when it isn't, and 3 when the indexer couldn't be
asked. `metis --help` lists every command.

Data lives in `$XDG_DATA_HOME/metis/` (override with `METIS_DATA_DIR`).

## Developing Notarize

Notarize is designed in [docs/NOTARIZE.md](docs/NOTARIZE.md). Mainnet isn't supported yet;
[docs/MAINNET.md](docs/MAINNET.md) lists what it needs. The in-app
backend is `src/notarize_native.rs` over `src/native/` (cargo feature
`native`, on by default). Its Midnight side lives in `midnight/`: the notary
contract (`midnight/contract`), a local devnet with test wallets and
end-to-end tests (`midnight/devnet`), and the Node sidecar
(`midnight/sidecar`). Metis deploys notary contracts itself
(`metis notarize --deploy`), so developing needs no Node.js either. The
sidecar is kept as a reference on Midnight's TypeScript SDK and a fallback:
`METIS_NOTARIZE_BACKEND=sidecar` makes the app notarize through it (it then
needs Node.js 22 and a proof server in Docker; see NOTARIZE.md §4).
NOTARIZE.md §9 ("What N2 does" … "What B4 does") explains how to run the
tests. In development Metis finds the sidecar
at `midnight/sidecar/dist/main.js` (`npm ci && npm run build` there);
`METIS_SIDECAR` and `METIS_NODE` override it and the `node` binary.

## Releases

Pushing a `v*` tag builds Linux and Windows assets and publishes a GitHub
release (`.github/workflows/release.yml`). The release description is the
tag's section of [CHANGELOG.md](CHANGELOG.md), followed by GitHub's
generated changelog link. To cut a release:

1. Rename `## Unreleased` in CHANGELOG.md to the new tag (for example
   `## v0.1.6`). List the features users will notice, and start a new empty
   `## Unreleased` above it.
2. Commit, then tag and push: `git tag -s v0.1.6 && git push origin main v0.1.6`.

A tag with no matching CHANGELOG section fails the workflow before anything
is published. Manual runs (`workflow_dispatch`) only build.

## Third-party assets and code

- Icons: [Lucide](https://lucide.dev) (ISC), see `assets/icons/LICENSE`.
  The isometric icons in `assets/icons/iso/` are made for Metis by
  `tools/iso_icons.py`.
- UI font: IBM Plex Sans (SIL OFL 1.1), see `assets/fonts/LICENSE-IBM-Plex.txt`
- UI widgets: gpui-component 0.5.1 (Apache-2.0)
- `vendor/xattr` is `xattr 0.2.3` (MIT/Apache-2.0) with a one-line patch so
  `gpui 0.2.2` builds against current `libc`

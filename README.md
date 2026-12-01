<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/metis-horizontal-reversed.svg">
    <img src="assets/brand/metis-horizontal.svg" alt="metis" height="96">
  </picture>
</h1>

Your light private project management system

> [!IMPORTANT]
> **Midnight Network status: `undeployed` (local devnet) & test networks only — NOT mainnet.**
>
> Metis's optional Midnight features (Notarize, Habit seals, Teams on Midnight, and Habit stakes) run on **Midnight `undeployed`** (local devnet) and test networks (**Preview** for shared notarization/seals; **Preprod** experimental). **Midnight mainnet is not supported yet** — do not use real funds. See [MAINNET.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/MAINNET.md) for what mainnet support requires. All local features (tasks, projects, habits, and folder/relay Teams) work offline without Midnight.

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
- Teams: share a project, see who's doing what, comment and follow
  everything in Activity, end-to-end encrypted (see [Teams](#teams))
- Habits: a weekly habit tracker with streaks, optionally sealed on
  Midnight, shared with your team, or staked on (see [Habits](#habits))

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
- `metis-<version>-android.apk`: Android 9 or newer (phones and tablets);
  open it on the phone and allow installing from your browser or file manager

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

`cargo test` tests the desktop app; `cargo test --workspace` also tests the
shared core (`crates/metis-core`) and the Android bindings
(`crates/metis-ffi`).

## Android

The Android app is in `android/`: Kotlin and Jetpack Compose over the same
Rust core as the desktop app (`crates/metis-core`), through UniFFI
(`crates/metis-ffi`). It reads and writes the same database format, settings
names and backups, so a backup moves between the two.

![Metis on Android: Today, Browse, Task Details and Habits](docs/screenshots/android/phone.png)

- **Tasks**: Today, Inbox, projects (list and board, sections, sub-projects,
  drag to reorder or to another column), labels and the other views, search,
  Task Details with sub-tasks, reminders, deadline and attachments.
- **Quick Add** with the same natural-language parsing (`Pay rent friday 9am
  p2 #Home @bills`), from the + button, the share sheet (text shared from any
  app) or the New task shortcut.
- **Habits**, with streaks; **reminders** as notifications with Done and
  Snooze 1h; **automatic backups**; Planify import; home-screen **widgets**
  for Today and Habits.
- **Teams** in an Activity tab: share a project through a relay, invite
  people, accept join requests, take tasks, set statuses, comment, share habit
  weeks and vouch for them. Team keys stay in the Android Keystore.
- **Midnight**: Notarize tasks, seal habit weeks and stake on habits (test
  networks), with the in-process prover, running in a foreground service.
- The four Icon & Color Sets in light and dark; tablets and unfolded
  foldables show Task Details beside the list.

![The four sets: Midnight Mono, Midnight Electric, Midnight Dusk, Classic](docs/screenshots/android/styles.png)

![A board, Quick Add, Activity and a team task](docs/screenshots/android/teams.png)

![A notarized task, Notarize settings, a sealed week, large fonts](docs/screenshots/android/midnight.png)

![Metis on a tablet](docs/screenshots/android/tablet.png)

```sh
nix-shell android/shell.nix --run 'cd android && ./gradlew assembleDebug'
```

The shell brings the Android SDK and NDK, JDK 21, `cargo-ndk` and rustup (add
the targets once: `rustup target add aarch64-linux-android x86_64-linux-android`).
Gradle builds the Rust library (with the Midnight prover; `-Pmetis.native=false`
leaves it out) and its Kotlin bindings, in `target-android/`. Tests:

```sh
cargo test -p metis-core -p metis-ffi                                   # Rust
nix-shell android/shell.nix --run 'cd android && ./gradlew testDebugUnitTest verifyRoborazziDebug'   # JVM + golden screenshots
nix-shell android/shell.nix --run 'cd android && ./gradlew connectedDebugAndroidTest'                # on a device or emulator
```

[ANDROID-TODO.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/ANDROID-TODO.md) lists what was built and checked.

## Notarize (optional — Midnight `undeployed` & testnets only)

> [!WARNING]
> **Test networks only (`undeployed` local devnet / Preview testnet).** Midnight mainnet is not supported yet; use only local devnet or test tokens (`tNIGHT` / `DUST`).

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

## Teams

Share a project with people you choose. Members say which tasks they'll
do, post status updates, comments and files; leads follow everything in
one feed. Every update is signed and end-to-end encrypted, and Metis
checks it before showing it. Nothing is shared until you set up a team
identity and share a project, and Teams works without Midnight: a folder
your team already syncs is enough.

![A team project: who's doing what, at a glance](docs/screenshots/teams-project.png)

### Who's doing what

In a team project, each task shows who has taken it and how it's going:
**Max · In progress**, **Ada · Blocked**. Open a task to see its **Team**
section: who's doing it, its status, and the thread of comments, status
changes and attachments, with a box to add your own.

| A lead follows a task | A member picks one up |
|---|---|
| ![Task details with the Team section and its thread](docs/screenshots/teams-task.png) | ![I'll Do This on a task nobody has taken](docs/screenshots/teams-member.png) |

- **I'll Do This** takes a task (one person at a time); **Release** gives
  it back.
- **Status**: in progress, blocked (with a reason), done or reopened, set
  by whoever took the task or by a lead.
- **Comments** and **Attach File…** (files are encrypted before they leave
  your computer; up to 25 MB).
- Leads own the task list: their edits, additions and deletions reach
  everyone; members keep private tasks of their own alongside.

### Activity

**Activity** in the sidebar is the feed of every team: who took what,
status changes, comments, people joining, newest first, with a filter per
team. Click an entry to open its task. Desktop notifications announce new
comments, status changes and commitments: on every task to a lead, on
their own tasks to a member.

![The Activity feed](docs/screenshots/teams-activity.png)

### Setting up a team

1. **Preferences → Accounts → Teams → Create Team Identity.** Metis shows a
   24-word recovery phrase once: write it down and keep it offline. It's
   the only way to replace your key if your computer is stolen, and to use
   your identity on another computer.
2. **Project ⋮ → Share with Team…** Choose where updates travel: a folder
   your team already shares (Syncthing, Nextcloud, Dropbox, a network
   share), or a relay's `https://` address.
3. **Team Settings → Save Invite…** and send the file privately. Whoever
   opens it (Preferences → Teams → Join a Team…, or drop it on the window)
   asks to join; you **Accept** them in Team Settings or from Activity.

| Share with Team | Team Settings | Your identity |
|---|---|---|
| ![Share with Team dialog](docs/screenshots/teams-share.png) | ![Team Settings with a join request](docs/screenshots/teams-settings.png) | ![Preferences → Teams](docs/screenshots/teams-prefs.png) |

### Privacy and trust

- **Signed and encrypted.** Updates are signed by their author and
  encrypted with the team key. The shared folder or relay only ever holds
  ciphertext; nobody without the key can read it.
- **Checked before shown.** Metis shows an update only if its signature,
  its place in its author's history and its author's role all check out;
  the rest are counted ("2 updates couldn't be verified"), never shown.
- **Removing someone** stops their new updates and moves the team to a new
  key they don't get. It can't take back what they already saw.
- **A stolen key can be replaced.** Each key commits in advance to the
  next one, which only your recovery phrase can produce. **Replace Key…**
  makes your teams refuse anything signed with the old key after your
  last real update.
- **The relay can't read anything.** `metis relay --data <dir>` (behind
  HTTPS) stores ciphertext, checks signatures, and lets unknown people post
  only their join request.

### On Midnight (optional)

With Notarize set up, **Record on Midnight** puts the team's leads and
rules in a team contract on [Midnight](https://midnight.network):

- **Up to 7 leads**, and **every lead must approve** a change to the team's
  rules, a new or removed lead, or pruning old updates. Members see each
  proposal and approval in Team Settings.
- **An inactive lead can be removed** after the policy's inactivity period
  and a notice period they can cancel by acting, so a lost key can't
  freeze the team.
- **Who is a member:** signed in by a lead, listed on-chain, or anonymous
  (advanced): members can post with a zero-knowledge proof that a member
  wrote it, not which one.
- **Anchoring:** the ids of important updates are recorded in batches, so
  they get a block time nobody can rewrite.
- **The team wallet pays** members' on-chain calls, so members need no
  wallet. Only hashes and ids are public; names and content never are.

The team contract's prover keys (about 214 MB) aren't in the repository:
Metis downloads each on first use and checks it against the hashes in
`midnight/team/managed/team/keys/provers.sha256` (`METIS_TEAM_KEYS_DIR`
points at a local copy).

Everything also works from the command line (`metis team …`, see below).
The design is in [docs/TEAMS.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/TEAMS.md).

## Habits

Track things you want to do a few days a week: "Run, 3× a week", "Read 20
minutes, 5× a week". **Habits** in the sidebar shows the current week as a
grid; click a day to tick it. Each habit shows how the week is going
(`2/3`) and its **streak**: how many weeks in a row it met its target. A
week that isn't over yet never breaks a streak.

![The Habits view: a week of habits grouped by project, sealed on Midnight](docs/screenshots/habits.png)

- **N days a week, any days.** The target is 1 to 7 days; which days is up
  to you. Weeks start on the day set in Preferences → General.
- **Catch up.** Step back with ‹ › (or `[` `]`) to tick days you forgot.
  Future days can't be ticked.
- **In a project or on its own.** A habit can belong to a project; the
  project then shows its habits above its tasks, with today's tick one
  click away. Deleting a project keeps its habits.
- **Archive** a habit you no longer follow without losing its history.
- **Summary & Productivity** shows how many habits are on track this week.
  Habit ticks never count towards your task goals.
- **Keyboard:** arrow keys move between days, `Space` ticks, `T` goes back
  to this week, `A` adds a habit.

| Add a habit | Export a sealed week's proof |
|---|---|
| ![New Habit dialog](docs/screenshots/habits-new.png) | ![A habit's menu with Export Proof](docs/screenshots/habits-proof.png) |

### Seal your weeks on Midnight (optional)

With Notarize set up, **Seal This Week…** in the Habits view's ⋮ menu
freezes the week's ticks and records a fingerprint on Midnight, like
notarizing a task. Afterwards you can prove what you had ticked by then:
**Export Proof** on a habit writes a proof for that habit alone, and
`metis verify-proof` checks it against the chain. On a local devnet:

```
✔ Valid. "Run, week of Nov 16, 2026: 3/3 days, target met" (habit week) existed in this form no later than block 20298, 21 Nov 2026 13:36 UTC, on Midnight undeployed.
```

The proof shows nothing about your other habits: each one is a salted
fingerprint in the seal. **Seal Each Week Automatically** seals last week
once it's over. A habit edited after its week was sealed says so. Each
seal is one transaction and a DUST fee; what's public is a random-looking
value, its time and your Notarize wallet.

### Share with your team

A habit in a team project can **share a week** with the team (its ⋮
menu): the habit's name, the week and how many days, never which days.
Teammates see it in **Activity** and can **Vouch** for it (or **Doubt**
it); the habit row then reads "shared, 2 vouched".

![A shared habit week in Activity, with Vouch and Doubt](docs/screenshots/habits-team.png)

### Stake on a habit (optional, test networks)

Put tNIGHT on a habit: **Stake on This Habit…** in its ⋮ menu locks an
amount per week for 1 to 52 weeks in a stake contract on Midnight. Each
week your **referee** (someone you trust, with their own Metis) marks it
met or missed: met, that week's amount comes back to you; missed, it goes
to an address you chose, or stays locked for good. A week the referee
doesn't settle within 2 days comes back to you, so an absent referee can't
take your stake. There's no early withdrawal.

| Stake on a habit | Stakes: your stakes and the weeks you referee |
|---|---|
| ![Stake on a habit dialog](docs/screenshots/habits-stake.png) | ![The Stakes window](docs/screenshots/habits-stakes.png) |

**Stakes…** in the Habits view's ⋮ menu shows the stake contract, your
stakes week by week (claim a week nobody settled), your referee id to give
to whoever you referee, and Met / Missed for their weeks. Metis only stakes
into a contract nobody can change (its maintenance authority is final) and
whose code matches this Metis. Public on Midnight: the amounts, the weeks,
the wallets, the referee's id and each week's outcome, never the habit.
Stakes are refused on mainnet, and for now need a developer build (the
contract's prover keys come from `midnight/stake/`). The contract and its
review are in [HABIT-STAKE-FINDINGS.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/HABIT-STAKE-FINDINGS.md).

The design, including what's planned next, is in
[docs/HABITS.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/HABITS.md).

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
metis habit list                 # this week's habits, ticks and streaks
metis habit check <name|id>      # tick today (--day YYYY-MM-DD for another day)
metis stake …                    # habit stakes on a local devnet (see --help)
metis relay --data <dir>         # run a team relay
```

`metis verify-proof` checks the proof file itself, then asks the public
Midnight indexer whether the commitment is on-chain and when. `--offline`
skips the indexer; `--indexer <url>` uses another one. It exits with 0 when
the proof is valid, 1 when it isn't, and 3 when the indexer couldn't be
asked. `metis --help` lists every command.

Data lives in `$XDG_DATA_HOME/metis/` (override with `METIS_DATA_DIR`).

## Developing Notarize

Notarize is designed in [docs/NOTARIZE.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/NOTARIZE.md). Mainnet isn't supported yet;
[docs/MAINNET.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/MAINNET.md) lists what it needs. The in-app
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

## Documentation

All of Metis's documentation (design docs, plans and mockups) lives in the
planning repository, in
[projects/solutions/metis/doc](https://github.com/honoratkablansi/midnight-dapp-dev-planning/tree/main/projects/solutions/metis/doc),
not in this repository. Put new documents there too. Only the README's
screenshots stay here, in `docs/screenshots/`.

| Document | What it covers |
|---|---|
| [TODO.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/TODO.md) | Remaining work and release roadmap |
| [DESIGN.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/DESIGN.md) | Overall design and scope |
| [NOTARIZE.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/NOTARIZE.md) | Notarize on Midnight |
| [MAINNET.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/MAINNET.md) | What mainnet support needs |
| [TEAMS.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/TEAMS.md) | Teams |
| [HABITS.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/HABITS.md) | Habits, seals and stakes |
| [HABIT-STAKE-FINDINGS.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/HABIT-STAKE-FINDINGS.md) | Habit staking contract findings and devnet run |
| [HABIT-STREAK-SPIKE.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/HABIT-STREAK-SPIKE.md) | Zero-knowledge habit streak proofs spike |
| [ANDROID.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/ANDROID.md) | Android app plan and repository layout |
| [ANDROID-TODO.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/ANDROID-TODO.md) | Android app build and verification checklist |
| [ANDROID-UX.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/ANDROID-UX.md) | Android visual and UX concept, with mockups |
| [LOGO.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/LOGO.md) | Logo and brand marks |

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

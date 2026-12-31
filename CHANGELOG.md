# Changelog

What each Metis release adds, newest first. The release workflow
(`.github/workflows/release.yml`) copies the section for a tag into that
tag's GitHub release description. Pushing a `v*` tag without a section
here fails the release. See "Releases" in the README.

## Unreleased

## v0.0.22-rc.4

- **Git TODO Sync Preferences UI polish (Desktop).** Labeled inputs above every
  field (full-width Repository URL, auto-derived Short name, Branch, File or
  glob), masked Access token field with visibility toggle, clean labeled rows
  for Schedule (`Use default` inheritance), Push Policy, optional 1-step
  **Link to Project** (+ **Allow Push** switch with immediate initial pull),
  a **Test** connection button, and a collapsible Add Repository form once
  repositories are configured.
- **Native Git, SSH & Duskforge transport (G5.1).** Added `Provider::Git` and
  `Provider::Duskforge` with automatic URL detection for `git@host:org/repo.git`,
  `ssh://`, `file://`, and `dusk://` / Duskforge remotes, isolated shallow bare
  cache, zero-checkout fast-forward plumbing pushes, SSH agent support, and
  ephemeral `0600` wiped-on-drop keyring SSH keys. Includes the contextual menu
  dismiss fix and Android `0.0.2-rc.4`.

## v0.0.22-rc.3

- **Contextual menu dismissal fix (Desktop).** Clicking anywhere outside an
  open contextual menu (including inside Preferences, Quick Add, Task Details,
  or inputs, with either left or right click) now reliably dismisses the menu
  without clicking through to controls underneath. Includes all Remote Git
  TODO Sync (G0–G4) changes from `v0.0.22-rc.2` (Android `0.0.2-rc.3`).

## v0.0.22-rc.2

- **Remote Git TODO Sync (pre-release, G0–G4).** Opt-in auto-pull and
  two-way auto-push for Markdown `TODO.md` / `ROADMAP.md` files in remote Git
  repositories (GitHub, GitLab, Forgejo/Gitea/Codeberg, and read-only raw
  HTTPS URLs), with zero network calls unless configured:
  - **Multi-pull, single-push per project:** Configure multiple Git TODO
    repositories globally, link any number of pull sources to a Metis
    project, and designate at most one Push Target per project (enforced in
    SQLite). Pull-only tasks never leak into the push repo.
  - **Flexible schedules (Daily `00:00` default):** Sync manually, on a
    periodic interval (`15m`, `30m`, `1h`, `6h`), or daily at `00:00` local
    midnight with automatic missed-window catch-up on launch/wake.
  - **Minimal-diff push & 3-way merge:** Span-preserving Markdown line
    patcher produces clean 1-line Git diffs without touching surrounding
    prose, tables, or links; pull-before-push 3-way merge flags conflicts
    with inline **Keep Mine / Keep Remote** resolution.
  - **Monorepo globs:** Patterns like `*/TODO.md` or `projects/**/ROADMAP.md`
    pull all matching files with folder-prefixed sections.
  - **Desktop, Android & CLI:** Preferences → Accounts → Git TODO Sync,
    project header `↓N ↑1` sync/push-target menu, Task Details provenance
    & conflict card, Android Compose UI + `WorkManager` background sync
    (`0.0.2-rc.2`), and `metis git source|link|set-push|pull|push|sync|status`.

## v0.0.21

- **Versioning reset.** Set the Metis desktop and Rust workspace version to
  `0.0.21`, and version the Android app independently starting at `0.0.1`
  (`android/app/build.gradle.kts`). Note: existing `v0.2.1` desktop installs
  will need to update manually, and existing `0.2.1` Android installs will need
  to uninstall before installing `0.0.1`.

## v0.2.1

- **Larger Android logo.** Scaled up the Android adaptive launcher icon
  (foreground and Android 13+ monochrome layers) to fit Android's 66dp safe
  zone, and enlarged the Metis symbol in the Browse top bar so the logo reads
  clearly on phones.
- **NixOS packaging.** Added `flake.nix`, `default.nix` and `nix/package.nix`
  so NixOS and Nix users can build or install Metis directly, with a Nix build
  check in CI.
- **Release checksums.** Releases now attach a `SHA256SUMS` file and include
  the SHA-256 checksums for every asset in the release notes.

## v0.2.0

- **Android app.** `android/` holds a Kotlin and Jetpack Compose app over the
  same Rust core as the desktop app: tasks, projects (list and board),
  labels, Quick Add, Habits, reminders, backups, widgets, Teams (Activity
  tab) and Midnight (Notarize, habit seals, stakes on test networks). Releases
  include a signed APK. See "Android" in the README. To share that code, the
  crate became a Cargo workspace: the desktop app stays at the root, the core
  moved to `crates/metis-core`, and `crates/metis-ffi` holds the Android
  bindings. The desktop app behaves the same.
- **New logo.** A cube that is half solid, half wireframe, for private and
  public state. It replaces the old mark in the title bar, the About dialog,
  the app icons (Linux, Windows) and the README.
- **Habits.** A weekly habit tracker: **Habits** in the sidebar shows the
  week as a grid, one click ticks a day, and each habit shows its progress
  (`2/3`) and how many weeks in a row it met its target. Habits can belong
  to a project (shown above its tasks), be archived, and be ticked from the
  command line (`metis habit list | add | check | uncheck`). Summary &
  Productivity shows how many are on track; habit ticks never count towards
  task goals. Backups include habits (backup version 5).
  - **Seal your weeks on Midnight** (with Notarize): freeze a week's ticks
    on-chain, then export a proof for one habit that `metis verify-proof`
    checks without revealing your other habits. Optionally seal every week
    automatically.
  - **Share with your team**: a habit in a team project can share a week
    (name and count, never which days); teammates vouch for it in Activity.
  - **Stake on a habit** (test networks, developer builds for now): lock
    tNIGHT per week in a stake contract; a referee marks each week met (it
    comes back) or missed (it goes to an address you chose, or stays
    locked). Unsettled weeks come back after 2 days. **Stakes…** shows your
    stakes and the weeks you referee.

  Designed in [docs/HABITS.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/HABITS.md).
- **Teams.** Share a project with people you choose (Project ⋮ → Share
  with Team). Members commit to tasks (**I'll Do This**), set a status
  (in progress, blocked, done), comment and attach files in the task's
  new **Team** section; leads follow everything in the new **Activity**
  view, and see who's doing what on list rows and board cards. Every
  update is signed and end-to-end encrypted, and checked before it's
  shown. Updates travel through a folder your team already shares
  (Syncthing, Nextcloud…) or a relay you run yourself (`metis relay`).
  Set up your team identity in Preferences → Accounts → Teams; its
  recovery phrase is the only way to replace a stolen key, and teams stop
  accepting the old one. Optionally, record the team on Midnight: the
  leads (up to 7) and the team's rules live in a team contract, every
  change needs every lead's approval, an inactive lead can be removed
  after a notice period, members can be listed on-chain, and updates are
  anchored in batches. `metis team …` does it all from the command line.
  Designed in [docs/TEAMS.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/TEAMS.md).
- **Icon & Color Sets.** Preferences → Appearance has a new choice of
  three Midnight sets, inspired by the Midnight brand colours (black, white
  and blue). Each comes with its own isometric icons, drawn in the same
  style as the Metis logo:
  - **Midnight Mono**, the new default: black, greys and white, with solid
    shaded icons. Everything is grey, including priority circles (stronger
    grey for higher priority), project and label colours, and overdue
    dates.
  - **Midnight Electric**: black and white with Midnight blue, and line
    icons.
  - **Midnight Dusk**: blue-tinted night and day colours, and two-tone
    icons.

  Each set has a light and a dark variant. The previous look (Zed
  palettes, accent colours, Lucide icons) is still there as **Classic**.
- **New installs:** the starter "Meet Metis" project no longer has an
  emoji. Existing projects keep theirs.

## v0.1.7

- **Dropdowns in Preferences open in a fixed place.** The Network menu on
  the Midnight page, and every other dropdown in Preferences (General,
  Sidebar, Appearance and so on), now opens right under its current value,
  wherever you click on the row. Before, it opened at the mouse pointer.

## v0.1.6

### Updates

- **Check for Updates** in About asks GitHub for the latest release. It only
  runs when you press it.
  While the GitHub repository is private, GitHub doesn't show its releases
  to the app, so the check says no published release was found. Update by
  running the new setup by hand.
- **Update from the Windows setup.** On copies installed with the setup,
  **Update and Restart** downloads the new setup, checks its SHA-256 against
  the release, installs it over the current copy and restarts Metis. Tasks
  and settings are kept. The portable `.exe` and the AppImage link to the
  release page instead.
- **The setup knows it's updating.** Run over an installed Metis, it keeps
  the folder, shortcuts and install mode, and says "Setup will update Metis
  0.1.5 to 0.1.6".

### Notarize on Midnight (optional, off by default)

- **Notarize a task or project.** Metis records a salted 32-byte fingerprint
  of a snapshot of the task or project on [Midnight](https://midnight.network).
  The task itself is not published. Use **Notarize…** in a task's or
  project's menu. The details panel then shows a **Notarized** tile with the
  date and block.
- **Notarized tasks stand out.** In list and board views, a notarized task
  shows a violet **Notarized** chip, and on the board its card gets a violet
  border. A task being notarized shows **Notarizing…**.
- **Proof files anyone can check.** **Export proof…** writes a
  `.metis-proof.json` file. `metis verify-proof <file>` checks the file and
  asks a public Midnight indexer whether the fingerprint is on-chain and
  when. `--offline` skips the indexer.
- **Built-in wallet, all in Rust.** Metis builds, proves and submits the
  transaction itself. It needs no Node.js, no proof server and no Docker.
  The seed is kept in the OS keyring. **Preferences → Accounts → Midnight**
  shows the address, the tNIGHT and DUST balances and the recovery phrase,
  and can restore a wallet from a phrase.
- **Ready for the Preview test network.** A shared notary contract is built
  in. **Get test funds** opens the faucet, and **Register for DUST** sets up
  fee payment. After the first sync, later syncs take seconds, because the
  wallet's chain state is kept in the data dir.
- **Command line:** `metis notarize --task|--project <id>`,
  `--register-dust` and `--deploy`. The notary contract is immutable once
  deployed.
- The zero-knowledge parameters (about 33 MB) are downloaded the first time
  you notarize, checked against pinned hashes, and cached.

Design and verification: [docs/NOTARIZE.md](https://github.com/honoratkablansi/midnight-dapp-dev-planning/blob/main/projects/solutions/metis/doc/NOTARIZE.md).

## v0.1.5

- **The app shows its release version.** About and `metis --version` show
  the release tag the build came from, instead of the crate version.

## v0.1.4

- **Narrow-window layout.** Below 720 px wide, the sidebar floats over the
  dimmed content instead of squeezing it.
- **Board scrollbar.** Boards wider than the window get a horizontal
  scrollbar.

## v0.1.3

- **Easier-to-read long descriptions.** In the details panel, a long
  description grows to about five lines and is then cropped. The new expand
  button opens it in a large editor dialog.

## v0.1.2

- **New look:** the Metis icon, mark and logo.
- **Windows installer** (`metis-<version>-setup-x86_64.exe`) with Start
  menu and desktop shortcuts. Uninstall it from Settings > Apps.
- **Option to hide the title bar** (Preferences). When the bar is hidden,
  the menu and window buttons move into the header.
- **Windows fixes:** the title bar's minimize, maximize and close buttons
  work, and moving and maximizing go through the native Win32 calls.
- **Compact task rows.**

## v0.1.1

- **Zed-style title bar** with the app menu and window controls.
- **New download formats:** a Linux AppImage and a portable Windows `.exe`
  replace the tar.gz and zip archives.
- **No console window on Windows.**

## v0.1.0

The first release of Metis, a local-first desktop task manager in Rust and
GPUI. Everything is stored in one SQLite file. There are no accounts, no
sync and no network calls.

- **Views:** Inbox, Today, Scheduled, Labels and more, plus projects with
  sections and subprojects.
- **Tasks:** subtasks, descriptions, priorities, due dates and times,
  labels, reminders, deadlines and attachments.
- **List and board views**, drag and drop, multi-select and bulk edits.
- **Quick Add with natural language**, for example
  `Pay rent friday 9am p2 #Home @bills`.
- **Quick Find** (`Ctrl+K`), keyboard shortcuts (`F1`), and light and dark
  themes.
- **Productivity summary**, automatic JSON backups, and restore.
- **Planify import:** `metis import-planify <file>...` imports Planify
  backups, and also works from the app. Metis backs up before every import
  and asks before replacing tasks.
- **Downloads:** builds for Linux (x86_64) and Windows (x86_64).

# Metis for Android: progress

Work happens on the `android` branch, in the worktree `../metis-android`, so the
uncommitted brand work on `main` stays untouched. Phases follow the plan in
`ANDROID.md` (planning repo) §7.

Legend: `[x]` done · `[~]` in progress · `[ ]` to do

## Setup
- [x] Worktree `../metis-android` on branch `android`
- [x] `android/shell.nix`: Android SDK (platform 36, build-tools 36.0.0, NDK 28.2, emulator, API 36 x86_64 image), JDK 21, cargo-ndk, rustup
- [x] Shell rebuilt with platform 36 + API 36 image; Android Rust targets installed (rustup)
- [x] Desktop baseline before the split: **270 passed, 0 failed, 10 ignored**

## A0: workspace split (no desktop behaviour change)
- [x] Split script ready (`/tmp/metis-split.py`)
- [x] Move GPUI-free modules to `crates/metis-core` (store, habits, notarize, notary, indexer, seed, sidecar, quick_parse, import, cli, team, stake, native, fixtures)
- [x] `metis-core`: Cargo.toml, build.rs, lib.rs, `VERSION`, `paths` override, `style` (Appearance/StyleSet out of theme.rs)
- [x] `settings.rs`: `gpui::Global` behind a `gpui` feature; `paths` override in store/settings/prover/team keys
- [x] New store functions for Android (`store_edit.rs` + tests): update/archive/favourite/delete project, rename/delete section, update/delete label
- [x] Indexer TLS: WebPKI roots on Android (platform verifier needs JNI)
- [x] Root `Cargo.toml` as workspace; desktop re-exports core modules so `crate::store` paths keep working
- [x] `cargo check --workspace --all-targets`: clean (no errors, no warnings)
- [x] Desktop builds; tests match the baseline: desktop 15 + core 259 passed (270 before the split + 4 new store_edit), 0 failed, 10 ignored; FFI 24/24
- [x] clippy: new code clean (metis-ffi, store_edit, paths, style); 17 warnings remain in moved `team/` code, from lints newer than that code (pre-existing, left as is to keep the move a pure move)

## A1: Android app
### Rust FFI (`crates/metis-ffi`, UniFFI 0.33)
- [x] API: projects, sections, labels, views (grouped like desktop), search, task CRUD, Quick Add (desktop parsing rules), reminders, habits, stats, backup/restore, Planify import, settings, verify-proof
- [x] Host tests (`src/tests.rs`)
- [x] Compiles on the host
- [x] FFI tests pass on the host: 22/22 (helper starts from an empty database: a new one has the "Meet Metis" sample)
- [x] Cross-compiles for `x86_64` with cargo-ndk (rustc 1.100); Gradle builds use `target-android/`, no debuginfo
- [x] Kotlin bindings generate (error type made `flat_error`: a `message` field clashed with `Throwable.message`)

### Gradle project (`android/`)
- [x] settings / version catalog (AGP 9.5.3, Kotlin 2.4.21, Compose BOM 2026.11.01)
- [x] `app/build.gradle.kts`: cargo-ndk + uniffi-bindgen + fonts wired as generated sources
- [x] Manifest: share target, New Task shortcut, proof-file VIEW, reminders receivers, no cloud backup
- [x] Resources: launcher adaptive icon (new brand symbol), notification icon, themes, strings
- [x] `tools/android_icons.py`: isometric icons → 123 tintable PNGs
- [x] Gradle wrapper 9.9.3 (generated outside the project: AGP 9.5 refuses nix's Gradle 8.14)
- [x] SDK overlay with platform 37.1 (current AndroidX needs compileSdk 37.1; nixpkgs stops at 36)
- [x] `./gradlew assembleDebug` succeeds
- [x] Kotlin deprecation warnings cleared (AutoMirrored icons, adaptive info V2, SliderState, bottom sheet state, BasicTextField → TextFieldState, compose test rule v2): app and tests compile with no warnings

### UI (Kotlin + Compose)
- [x] Theme: 4 style sets × light/dark, IBM Plex Sans, priority/item/filter colours
- [x] Navigation: Today · Inbox · Habits · Browse (bottom bar / rail on tablets), FAB → Quick Add
- [x] Browse: smart-view tiles, productivity card, projects, more views, verify proof
- [x] Task lists: views, projects (sections, collapse, list/board), labels, swipe complete / tomorrow
- [x] Task Details: title, property grid, reminders, description, sub-tasks, delete
- [x] Quick Add sheet with live parsing chips
- [x] Habits: week navigator, 7-day strip, streaks, add/edit/archive/delete
- [x] Search, Labels, Productivity, Settings (appearance, tasks, reminders, goals, backups, import, clear)
- [x] Reminders: exact alarm + 15-min WorkManager check, notification Done / Snooze 1h, boot re-arm
- [x] Compiles (no errors)
- [x] Tests written: `DatesTest` (JVM), `CoreTest` + `UiTest` + `ReminderTest` (instrumented), `ScreenshotTour`
- [x] Tests pass: CoreTest 2/2, UiTest 2/2, ReminderTest 1/1 (notification with Done / Snooze 1h, shown once), DatesTest 5/5
- [x] Release build (R8 + optimised Rust, arm64-v8a + x86_64): 20 MB APK, runs; JNA bindings survive R8
- [x] Fix: release build lost the isometric icons (resource shrinker; `res/raw/keep.xml` keeps `iso_*`)
- [x] Emulator: AVD `metis36` (API 36 google_apis x86_64, headless, KVM); APK installs and runs on real data
- [x] Screens checked: Today (overdue + today groups), Inbox, Habits (empty state), Browse (tiles, projects, more views), project list view with sections; launcher icon shows the new brand symbol
- [x] Tests on the emulator: CoreTest 2/2, UiTest 2/2 (Quick Add end to end, Browse); JVM DatesTest 5/5
- [x] Screenshots via `ScreenshotTour` instrumented test: 6 screens × 4 style sets + settings + scheduled
  - [x] Mono Light: Today, Browse, project, Task Details, Quick Add (parsing chips: Friday 09:00 · P2 · bills), Habits
  - [x] Electric Dark: Today
  - [x] Electric Dark, Dusk Dark, Classic Light full sets; Mono Dark Settings and Scheduled (26 screenshots)
- [x] Fix: status-bar icons were dark on dark themes (system bar style now follows the app theme)
- [x] Fix: bottom bar lost its highlight inside a project/task; tapping the current tab now returns to its top
- [x] Fix what the screenshots show: status-bar contrast, tab highlight/reselect, habit-day circles too faint on dark sets

## A1 completion
### Features
- [x] Tablet / foldable: Task Details pane beside the list at >= 840dp (`LocalOpenTask` picks pane or screen)
- [x] Drag and drop: project/Inbox lists reorder by long-press drag (across sections; TalkBack Move up/down actions); board cards drag to another column
- [x] Sub-projects: tree on Browse, rows on the project screen, "Inside" in the project dialog, cycle-safe `set_project_parent` (+ tests)
- [x] Archived projects screen (unarchive / delete), linked from Browse
- [x] Attachments in Task Details (pick with persisted access, open, remove; desktop paths say "on another device")
- [x] Views on Browse (show/hide, reorder; shared `views_order_visible`); Home view setting opens at launch
- [x] Automatic backups: daily WorkManager job, picked folder (SAF) or app storage, keep N, Back up now
- [x] "Undo after completing" setting (shared `complete_task`)
- [x] Home-screen widgets (Glance): Today list (tick to complete, tap to open, + for Quick Add), Habits (tick today); refreshed after every change
- [x] Accessibility: checkboxes name their task, Move up/down actions for reordering, ContrastTest (WCAG) over all 9 theme variants; large-font screenshots in the tour
### Tests
- [x] Instrumented FlowsTest 13/13: projects (create/edit/archive/unarchive), sub-projects, list reorder + board move, Task Details (priority, pin, description, attachments, opened by intent), habits, search, settings persist, home view, backup + restore, share intent, New task shortcut, proof file, Today widget
- [x] Golden screenshot tests on the JVM (Roborazzi): components in 8 style variants, `verifyRoborazziDebug` in CI
- [x] ARM64 build checked: arm64-v8a library builds with the prover (ELF AArch64, 49 MB); running it on a real phone is for you (no phone here)
### Screenshots
- [x] Reviewed set committed to docs/screenshots/android (phone, four sets, Teams, Midnight, tablet) and shown in the README; ScreenshotTour: 34 screens (6 per set × 4, settings, scheduled, board, Activity, team task, Notarized, Midnight, large fonts, tablet × 2)

## A2: Teams on Android
- [x] Android Keystore behind `SeedStore` / `KeyStore`: core `secrets` vault hook + `KeystoreVault` (AES-256-GCM key in AndroidKeyStore, files in no_backup/)
- [x] Teams over the relay (FFI: identity, create, invite, join, sync, accept/remove, commit, status, comment, thread, habit weeks, vouch; Rust test with a real relay, lead + member); background sync every 15 min (WorkManager)
- [x] Invites from the share sheet / opening a file (detected by content), Invite someone… sends one through the share sheet
- [x] Activity tab (5th tab): feed per team with filter chips, join requests (Accept / Decline), Vouch / Doubt on shared weeks, pull to sync; project ⋮ Share with a team / Invite / Team members / Sync; Task Details Team section; Habits Share this week
- [x] Fix: the recovery phrase was never shown (the set-up panel left the screen when the identity appeared)
- [x] Tests against a local `metis relay`: Rust lead+member test, and TeamsTest on the emulator (identity + phrase, share, Activity feed, take, status, comment) via `adb reverse`
- [x] Screenshots of Activity and a team task (join requests: covered by TeamsTest/Rust test, not shot)

## A3: personal sync
- [x] Decided (user, 2026-11-30): no personal sync for now; move data with backup/restore, share through Teams

## A4: Midnight on Android
- [x] Cross-compile the `native` prover: x86_64 (50 MB) and arm64-v8a (49 MB, ELF AArch64) with aws-lc-sys, blst, ledger, zkir; Gradle builds it in by default (`-Pmetis.native=false` to leave it out)
- [x] Notarize FFI (`midnight.rs`: settings, wallet status, register DUST, deploy on devnet, notarize, notarizations, proof export; engine kept alive, submissions recorded at once) and UI (Settings → Midnight with the wallet; Task Details Notarize tile + Export proof; `NotarizeService` foreground service with progress); ZK params go to the app cache (`paths::cache`)
- [x] Habit seals (FFI: seal a week, seal status, one habit's proof; Habits Seal button) and stakes (FFI: stake on a habit, stakes week by week, settle as referee, claim, deploy on devnet; Stake dialog, Stakes screen, referee id)
- [x] MidnightTest on the local devnet (midnight/devnet; adb reverse 19944/18088), on the emulator with the native build: wallet synced from the phone and funded (1000 tNIGHT, block 485); DUST registered from the phone; task notarized from Task Details through the foreground service (block 1132), proof verifies; habit week sealed (block 1137), habit proof verifies; stake made from the phone (weeks aligned with the habit week), listed week by week, settle reaches the contract (refused "week not over" on the 7-day production contract; settling itself is checked with the desktop CLI's `--dev-week`, and the apps only use the production contract)
- Fixes found on the way: stack overflow when proving on the caller's thread (engine calls now on a 64 MB-stack thread); stake prover keys missing on the phone (packed into debug builds); stake weeks now start with the habit week (`starts`)
- [x] Fix: Midnight's ZK parameter cache is found through $MIDNIGHT_PP/$XDG_CACHE_HOME/$HOME, none set on Android: the app sets MIDNIGHT_PP to its cache before Rust starts
- [x] Fix: proving panicked ("Expect rustls-platform-verifier to be initialized"): midnight-base-crypto downloads the ZK params with reqwest + the platform verifier, which needs the app context on Android. Added a JNI `TlsInit.init(context)` next to the UniFFI bindings and the verifier's Android component (org.rustls:rustls-platform-verifier, version from Cargo.lock); panics are now logged to logcat
- [x] Screenshots of the Notarized tile, Midnight screen, sealed week (Habits: Sealed)
- [x] Fixes from the screenshots: feed said "You is doing it" (now "took it", "marked it blocked"); a team's creator showed "asked to join" (now "joined"); an empty "No section" board column took the first page
- [ ] Phone measurements (memory, proof time): needs a real phone, for you. On the x86_64 emulator: notarize proof + submit + block ≈ 30–40 s, seal ≈ 25 s, stake ≈ 25 s

## Release (decided: signed APK on GitHub Releases)
- [x] Signing key generated outside the repo (`~/.local/share/metis/release/`, mode 600; SHA-256 1B:8E:96:D0…5F:C8); CI reads it from secrets METIS_KEYSTORE_B64 / METIS_KEYSTORE_PASSWORD / METIS_KEY_ALIAS (to add on GitHub: for you)
- [x] Version from the git tag (`-Pmetis.version`; versionCode 1.2.3 → 1002003)
- [x] Release workflow: `android` job builds the signed APK on v* tags; the release step attaches it (skipped with a warning if the secrets are missing)
- [x] README download section (the APK in each release)

## Wrap-up
- [x] CI workflow `.github/workflows/android.yml` (path filters; core+FFI tests, debug APK, unit tests, lint)
- [x] Docs: README "Android" section, CHANGELOG entry, planning doc (status, layout: desktop stays at the repo root)
- [x] Commit the brand work on main (user's staged changes, own commit: 3224256; README documentation note: df3da8c)
- [x] Final full test run (native build, fresh emulator): Rust desktop 15 + core 259 + FFI 24; JVM DatesTest 5, ContrastTest 2, GoldenTest 8; emulator CoreTest 2, UiTest 2, ReminderTest 1, FlowsTest 13, TeamsTest 1; MidnightTest on the devnet and ScreenshotTour (34 screens) run separately
- [x] Commit the android branch; merge into main


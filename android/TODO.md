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
- [x] Desktop builds; tests match the baseline: desktop 15 + core 258 = 273 passed (270 + 3 new store_edit), 0 failed, 10 ignored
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
- [ ] Tablet / foldable: list-detail pane (Task Details beside the list at >= 840dp)
- [ ] Board: long-press drag between columns; list: long-press drag to reorder
- [ ] Sub-projects (parent/child projects, like the desktop)
- [ ] Archived projects screen (unarchive)
- [ ] Attachments in Task Details (pick a file, open, remove)
- [ ] Views: choose which show on Browse and in what order; home view setting
- [ ] Automatic backups (daily, to a folder picked once; keep N)
- [ ] "Complete with undo" setting
- [ ] Home-screen widgets: Today list, habit ticks
- [ ] Accessibility: TalkBack labels, large fonts, contrast in all 8 theme variants
### Tests
- [ ] Instrumented: projects (create/edit/archive/delete), sections, board move, Task Details fields, habits, search, settings persist, backup export/restore, share intent, shortcut, verify proof
- [ ] Golden screenshot tests on the JVM (fail on visual changes)
- [ ] ARM64 build checked (no phone attached here: arm64 library built and inspected; run on a phone is for you)
### Screenshots
- [ ] Reviewed set committed to docs/screenshots/android (phone + tablet, light + dark) and shown in the README

## A2: Teams on Android
- [ ] Android Keystore behind `SeedStore` / `KeyStore`
- [ ] Teams over the relay; background sync (WorkManager)
- [ ] Invites from the share sheet / opening a file
- [ ] Activity tab (5th tab), join requests, Vouch / Doubt
- [ ] Tests against a local `metis relay`; screenshots of team project, Activity, join request

## A3: personal sync
- [x] Decided (user, 2026-11-30): no personal sync for now; move data with backup/restore, share through Teams

## A4: Midnight on Android
- [ ] Cross-compile the `native` prover for aarch64 (aws-lc-sys, blst)
- [ ] Notarize: foreground service with progress, ZK params cached in app storage
- [ ] Habit seals and stakes on Android
- [ ] Tests (devnet where available); screenshots of Notarized tile, Notarize sheet, sealed week
- [ ] Phone measurements (memory, proof time): needs a real phone, for you

## Release (decided: signed APK on GitHub Releases)
- [ ] Signing key generated outside the repo; CI reads it from secrets
- [ ] Version from the git tag
- [ ] Release workflow attaches the APK next to the desktop builds
- [ ] README download section

## Wrap-up
- [x] CI workflow `.github/workflows/android.yml` (path filters; core+FFI tests, debug APK, unit tests, lint)
- [x] Docs: README "Android" section, CHANGELOG entry, planning doc (status, layout: desktop stays at the repo root)
- [ ] Commit the brand work on main (user's staged changes, own commit)
- [ ] Commit the android branch; merge into main; remove the extra worktree


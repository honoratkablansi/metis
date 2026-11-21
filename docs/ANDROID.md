# Metis on Android: what it takes

Status: **not started** (2026-11-21). Mobile was left out of scope for v1
([DESIGN.md](DESIGN.md) §1). This file lists what building an Android app needs,
based on the current codebase. Items marked ⏳ are unknowns to verify by building
and measuring before the phase that needs them.

## Summary

Most of Metis's core logic is already decoupled from GPUI. The domain model,
SQLite store (`store.rs`), natural-language parser (`quick_parse.rs`), Habits
(`habit.rs`, `habit_seal.rs`, `habit_stake.rs`), Teams protocol (`team/`),
proof verification (`notary.rs`, `indexer.rs`), and native Midnight backend
(`notarize.rs`, `notarize_native.rs`, `native/`, `stake/`) have **zero** `gpui`
imports. The only desktop UI coupling in core modules is `use gpui::Global;`
and `crate::theme::{Appearance, StyleSet}` in `settings.rs`. Key custody
(`SeedStore`, `KeyStore`) and Teams transport (`Carrier`) are already behind
traits.

Six things are needed:

1. splitting the crate into a Cargo workspace (`metis-core`, `metis-desktop`,
   `metis-ffi`);
2. a native Android UI (GPUI does not support Android);
3. Android platform adapters (Keystore, reminders/notifications, SAF files,
   background sync);
4. a decision and ARM64 spike for Midnight in-process proving on mobile;
5. a decision on personal Desktop ↔ Android sync;
6. Android build and CI tooling.

---

## 1. Workspace split (`metis-core`)

`Cargo.toml` is currently a single binary crate. Split it into a Cargo
workspace with zero behaviour change on desktop:

- **`metis-core` (lib):** `store`, `habit`, `habit_seal`, `habit_stake`,
  `quick_parse`, `import`, `settings`, `notary`, `indexer`, `seed`, `team`
  (client), and optional `native` / `stake` features.
- **`metis-desktop` (bin):** `gpui` + `gpui-component` UI, CLI, `notify-rust`,
  `keyring`, `tiny_http` relay server.
- **`metis-ffi` (`cdylib`):** thin **UniFFI** layer exposing `metis-core` to
  Kotlin with generated bindings.

Desktop assumptions to untangle in `metis-core`:

- **`settings.rs`:** move `Appearance` and `StyleSet` out of `theme.rs` (which
  imports `gpui`) into `metis-core`, and implement `gpui::Global` in
  `metis-desktop` (via a newtype or feature gate).
- **App paths:** replace `dirs::*` / `$HOME` / `$XDG_CACHE_HOME` lookups in
  `store.rs`, `settings.rs`, `native/prover.rs` and `native/team_keys.rs` with
  explicitly injected paths (`Context.filesDir` and `Context.cacheDir` from
  Android).
- **Desktop-only dependencies:** gate `keyring` (`seed.rs`, `team/keystore.rs`)
  and `tiny_http` (`team/relay.rs` server) behind Cargo features so they are
  not compiled for Android targets.

---

## 2. Android UI layer

GPUI targets desktop GPUs only (Linux, macOS, Windows), so Android needs its
own UI layer calling into `metis-core`:

- **Recommended stack:** **Kotlin + Jetpack Compose** over **UniFFI**, built
  with `cargo-ndk` (`arm64-v8a` for phones, `x86_64` for emulators). *(If iOS
  is planned in the near term, Flutter + `flutter_rust_bridge` or Kotlin
  Multiplatform are alternatives.)*
- **Shared visual identity:** bundle `assets/fonts/` (IBM Plex Sans), convert
  the Lucide and isometric SVG sets (`assets/icons/`, `assets/icons/iso/`) to
  Android Vector Drawables, and mirror the four palettes (`Midnight Mono`,
  `Midnight Electric`, `Midnight Dusk`, `Classic`).
- **Mobile UX:** adapt the desktop three-pane Planify layout to mobile patterns:
  - bottom navigation (`Today`, `Inbox`, `Projects`, `Habits`, `Activity`);
  - floating Quick Add using `quick_parse`;
  - bottom sheets for Task Details, filters and menus;
  - swipe actions for complete / reschedule;
  - optional home-screen widgets (Today list, one-tap Habit ticks).

---

## 3. Android platform adapters

| Desktop crate / assumption | Android replacement |
|---|---|
| `keyring` (`seed.rs`, `team/keystore.rs`) | Implement `SeedStore` and `KeyStore` over UniFFI callback interfaces backed by **Android Keystore** (hardware-backed AES-GCM key wrapping in app-private storage, optionally gated by `BiometricPrompt`). |
| `notify-rust` (`workspace.rs`, `team_ui.rs`) | `AlarmManager` / `WorkManager` + Android Notification Channels (`POST_NOTIFICATIONS` on Android 13+) + `BOOT_COMPLETED` receiver to re-arm reminders after reboot. |
| Raw file paths (attachments, backups, invites, `.metis-proof.json` export) | **Storage Access Framework (SAF)** (`content://` URIs) + Android Share Sheet / intent filters for opening invite and proof files. |
| Shared folder sync (`FolderCarrier`) | Prefer the **Relay** carrier (`https://`) with `WorkManager` periodic sync; Android Scoped Storage makes third-party synced folders unreliable. |

---

## 4. Midnight and in-process ZK proving on Android

The `native` feature compiles `midnight-ledger-v9`, `midnight-zkir` (v2 and v3),
`aws-lc-sys`, `blst` and bundled `rusqlite`.

- ⏳ **Cross-compilation:** verify `aarch64-linux-android` builds cleanly under
  Android NDK + CMake + Rust 1.95+, especially `aws-lc-sys` and `blst` assembly
  targets.
- ⏳ **Memory, time and storage on phones:**
  - The in-process prover adds ~32 MB to the desktop binary; SRS/DUST ZK
    parameters are ~33 MB; team contract prover keys are ~214 MB.
  - Proving can spike RAM (risking Android's OOM killer) and run for tens of
    seconds on mobile CPUs; it must run inside a foreground service or
    expedited `WorkManager` job so the OS does not kill the process mid-proof.
  - `MidnightDataProvider` reads `$MIDNIGHT_PP`, `$XDG_CACHE_HOME` or `$HOME`
    (`native/prover.rs`), so Android init must point `MIDNIGHT_PP` at
    `cacheDir/midnight/zk-params`.
- **Practical split:**
  - **v1 (`--no-default-features`):** ships without the in-process prover —
    full Tasks, Projects, Habits, Backups, E2E-encrypted Teams over Relay, and
    offline + indexer proof verification (`notary.rs`, `indexer.rs`).
  - **v2 (`native` on ARM64):** benchmark in-process proving on real Android
    devices for Notarize, Habit Sealing, Stakes and on-chain Team governance
    (or offer an optional remote proof server / desktop companion fallback if
    mobile RAM is too tight).

---

## 5. Personal Desktop ↔ Android sync (open decision)

Metis currently has no personal sync: only Team projects sync (via shared
folder or `metis relay`). Before building mobile, decide between:

1. **Standalone + Teams first:** manual encrypted backup export/import for
   personal data, Relay sync for Team projects.
2. **Personal E2E-encrypted sync:** reuse the existing signed + encrypted Teams
   event log and `metis relay` as a single-user sync stream keyed from the
   user's recovery phrase (safe across devices, unlike syncing the raw SQLite
   file).

---

## 6. Build and CI tooling

- Android SDK, Android NDK, JDK 17+, Gradle, `cargo-ndk`, and Rust targets
  `aarch64-linux-android` and `x86_64-linux-android`.
- Extend `shell.nix` (or add a dedicated Android shell) for reproducible local
  builds, and add a GitHub Actions workflow for debug/release APK/AAB builds.

---

## 7. Phased plan

| Phase | Scope |
|---|---|
| **A0** | Workspace split (`metis-core`, `metis-desktop`), path injection, feature-gate desktop crates (`keyring`, `tiny_http`). Zero desktop regressions. |
| **A1** | Android shell (Kotlin + Jetpack Compose + UniFFI) with Tasks, Projects, Quick Add, Habits, local reminders, backups, themes and isometric icons (`--no-default-features`). |
| **A2** | Teams on Android: Android Keystore `KeyStore`, Relay carrier, invite import/share, Activity feed, background sync notifications. |
| **A3** | Personal Desktop ↔ Android encrypted sync (if chosen in §5). |
| **A4** | Midnight on Android: ARM64 NDK cross-compile spike and device benchmarks for in-process proving (Notarize, Habit Seals, Stakes). |

## Open decisions

1. **UI stack:** Native Android (Kotlin + Jetpack Compose) vs. cross-platform
   (Flutter / KMP) if iOS is near-term.
2. **Personal sync:** Standalone + Teams first, or Desktop ↔ Android personal
   sync in scope.
3. **Midnight in v1:** Start with `--no-default-features` (verify-proof only)
   or run the ARM64 native-proving spike up front.

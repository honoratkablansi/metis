# Metis — Remaining Work & Roadmap

Legend: `[x]` done · `[~]` in progress · `[ ]` to do

## Phase 1 — Land the Android Merge & Clean Up Git
- [x] Verify `git status` and confirm `CHANGELOG.md` conflict resolution has no markers and keeps both Android app and New logo entries (also caught stray staged `android/.TODO.md.swp` to remove before committing)
- [x] Run Rust workspace tests (`cargo test --workspace`) on the merged tree (desktop 15, core 259, FFI 24 — all passed)
- [x] Run Android JVM unit tests, golden screenshot verification, and lint (`./gradlew testDebugUnitTest verifyRoborazziDebug lintDebug`) — fixed 4 lint errors (`MainActivity.kt`, `MetisRoot.kt`, `SettingsScreen.kt`), all checks pass
- [x] Finalize the merge commit on `main` (`3b37fbb`)
- [x] Remove the `../metis-android` worktree and delete the `android` branch (also pruned stale worktree refs)
- [x] Push `main` to `origin` and confirm CI (`.github/workflows/android.yml`) passes (run #46414439438: `metis-core and metis-ffi tests` ✓, `Debug APK` ✓)

## Phase 2 — Polish & Cut the Next Release
- [x] Fix the 17 pre-existing clippy warnings and remove `#![allow(dead_code)]` in `crates/metis-core/src/team/` (`cargo clippy --workspace --all-targets -- -D warnings` clean)
- [x] Clean up stale comments in `crates/metis-core/src/native/mod.rs` and `src/notarize_ui.rs`
- [x] (User) Add GitHub Actions secrets for signed APK releases (`METIS_KEYSTORE_B64`, `METIS_KEYSTORE_PASSWORD`, `METIS_KEY_ALIAS`)
- [ ] (User) Test release ARM64 APK on a physical Android phone and record memory + proving times (`android/TODO.md`)
- [x] Make `honoratkablansi/metis` PUBLIC before releasing and publish the `team-keys-v1` release asset (15 `.prover` files from `midnight/team/managed/team/keys/`, `--latest=false`; verified unauthenticated `/releases/latest` → `v0.1.7` and `team-keys-v1` download)
- [x] Dry-run `.github/workflows/release.yml` via `workflow_dispatch` (run #46530426638: Linux AppImage ✓, Windows `.exe` + installer ✓, signed Android APK ✓)
- [x] Promote `## Unreleased` in `CHANGELOG.md` to `## v0.2.0`, add fresh `## Unreleased`, commit, sign-tag (`git tag -s v0.2.0`), and push (published: https://github.com/honoratkablansi/metis/releases/tag/v0.2.0 — Linux AppImage, Windows setup & portable `.exe`, signed Android APK)

## Phase 3 — Make Habit Staking Release-Ready (H7 release)
- [ ] Implement fetch-on-first-use + pinned SHA-256 verification for stake prover keys in `crates/metis-core/src/stake/keys.rs` (mirroring `native::team_keys`)
- [ ] Publish stake prover keys as a release asset (`stake-keys-v1`) and remove debug-only bundling in `android/app/build.gradle.kts`
- [ ] Deploy an immutable (empty maintenance committee) production `habit_stake` contract on Preview and set it as the default in `crates/metis-core/src/settings.rs`
- [ ] Verify open items from `midnight/stake/FINDINGS.md` §7.7 on Preview (production settle/expire, lock mode on-chain, guaranteed vs. fallible offer section)
- [ ] Remove "developer builds only" caveats from `README.md` and `CHANGELOG.md`

## Phase 4 — Habit Streak Proofs & Self-Settle Staking (H6)
- [ ] Turn the H6 Poseidon-leaf spike into a production Compact contract with deadline-checked seals
- [ ] Extend `midnight/stake/habit_stake.compact`: add `claim(id, k, ...)`, allow `SettleMode::self_settle` in `stake()`, treat unclaimed self-settle weeks as missed in `expire()`
- [ ] Rebuild reproducibly (`./build.sh --check`), regenerate fixtures (`npm run fixtures`), and update Impact programs + drift tests in `crates/metis-core/src/stake/program.rs`
- [ ] Verify self-settle end-to-end on local devnet
- [ ] Expose self-settle staking in Desktop and Android UIs

## Phase 5 — Midnight Preprod & Mainnet Support
- [ ] Verify Preprod node/indexer endpoints and deploy a built-in shared notary contract (`crates/metis-core/src/notarize.rs`)
- [ ] Implement Mainnet support per `MAINNET.md` in the planning repo (`settings.rs`, `indexer.rs`, immutable contract deployments, fee/DUST & prover-key pin checks, keep staking gated until audited)

## Phase 6 — Optional Parity & Backlog
- [ ] Android Teams parity (`crates/metis-ffi/src/teams.rs` + Compose UI): encrypted file attachments
- [ ] Android Teams parity: key replacement / restore
- [ ] Android Teams parity: on-chain team contract governance & anonymous posting
- [ ] Desktop Preferences (`src/preferences.rs`): implement or remove "Soon" stubs (System Accent Color, Todoist / Nextcloud / CalDAV, Calendar Events)

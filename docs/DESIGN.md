# Metis: Design Document

> Your light private project management system.
> **Layout, features and preferences modelled on [Planify](https://github.com/alainm23/planify). Window chrome (side panel, header, status bar) modelled on [Zed](https://github.com/zed-industries/zed).**
> Stack: Rust + GPUI + gpui-component. Local-first and private. No network sync.

Status: **v0.3.6** (2026-11-19), branch `feat/gpui-component` (built on `feat/gpui-planify-layout`).
Items marked ✅ are built and were checked by hand in a headless session. ⏳ marks planned work.

| Version | Highlights |
|---|---|
| v0.1 | Design draft (Zed-first shell) |
| v0.2 | Planify layout + Zed chrome, store, views, inline editing, Quick Add/Find, full Preferences dialog, backups |
| v0.3 | gpui-component adopted. M4 cleared: drag & drop, multi-select, board view, due times and reminders. Restore from backup, import from Planify, Summary & Productivity, macOS native chrome |
| v0.3.1 | Planify backup files: listed automatically, drag & drop onto the window, `metis import-planify` command line; subtasks with a missing parent reported; empty backups refused |
| v0.3.2 | Imports recognise tasks that already exist and **ask whether to replace or skip them**; `metis restore` asks before replacing all tasks; backups never overwrite each other |
| v0.3.6 | Panel menus **anchored to their tile** (same place wherever you click); **Planify-style add dialog** (name, description, toolbar, Project → Section footer, send); **sub-tasks as cards** with description and tooltip |
| v0.3.5 | Board cards **fit their content** (full title, one-line description, tags right below); **Planify-style details panel** sliding over the content (Title, Properties tiles, Description, Sub-tasks, Attachments); new **deadlines** and **attachments** |
| v0.3.4 | List rows show date/labels **on the title line**; Labels card shows its count; **board restyled like Planify** (uniform cards, pills, cropped descriptions) |
| v0.3.3 | **Restore accepts Planify backups** (Cancel / Import Instead / Restore) in the app and on the command line; restore refuses if the safety backup fails; messages wrap |

---

## 1. Goals and non-goals

**Goals**
- A fast, keyboard-first desktop task manager that **looks and is arranged like Planify**, drawn with Zed's flat, dense chrome.
- Feature parity with Planify's core (§4).
- **The same Preferences dialog as Planify**: the same pages, options, wording and defaults (§5).
- Local-first and private: one SQLite file on disk, no account, no telemetry, no network calls unless you enable Notarize (it then talks to a Midnight node and indexer, and once to `srs.midnight.network` for the proving parameters; it proves in-process, with no Node, proof server or Docker). The other exception is `metis verify-proof`, which reads from a public Midnight indexer (Notarize, N1).
- Light: starts quickly and stays idle at near-zero CPU.

**Non-goals**
- Cloud sync (Todoist / Nextcloud / CalDAV). The Accounts page is a placeholder.
- Multiple "spaces" or databases (decided: no).
- Collaboration and mobile (deferred).
- Midnight integration beyond the opt-in **Notarize** feature (off by default), which is designed in [NOTARIZE.md](NOTARIZE.md). In the app since N3.

---

## 2. Stack

| Concern | Choice | Notes |
|---|---|---|
| UI framework | `gpui = "=0.2.2"` (crates.io) | Official upstream, version pinned. |
| Widgets | `gpui-component = "=0.5.1"`: Input (single and multi-line), DatePicker/Calendar, Switch, Button, BarChart, Progress, Root | 0.5.1 is the last release built on official `gpui 0.2.x`. 0.6+ moved to the `gpui-pre` fork (a Zed snapshot), which would mean porting the whole app. Its theme is synced to the Metis palette (`Theme::apply_to_components`). |
| Own helpers | `src/ui.rs`: icon button, radio/checkbox indicators, preference row/group, stepper, popover menu | Modelled on Zed's `ui` crate. |
| Storage | SQLite via `rusqlite` (bundled) | The whole dataset is cached in memory; every write goes straight to SQLite. |
| Dates | `chrono` + a hand-written natural-language parser | `src/quick_parse.rs` |
| Notifications | `notify-rust` | Reminder notifications (D-Bus on Linux). |
| Settings | `serde` JSON at `$XDG_CONFIG_HOME/metis/settings.json` | Mirrors Planify's GSettings schema. Missing keys fall back to defaults. |
| Icons | Lucide (ISC), embedded with `rust-embed` | `assets/icons/`, including the names gpui-component asks for. |
| UI font | IBM Plex Sans (OFL), bundled | Zed's UI typeface. GPUI doesn't render bold for variable system fonts such as Adwaita Sans. |
| HTTP | `ureq` 3 (blocking, rustls with ring, platform certificate verifier) | Only `metis verify-proof` uses it, for one GraphQL query to a Midnight indexer. |
| Midnight | `midnight-onchain-state` 4, `midnight-base-crypto` 1, `midnight-serialize` 1, `midnight-storage` 3; with the default feature `native`: `midnight-ledger-v9` 1 (`proving`), `midnight-zkir` 2 and 3, `midnight-zswap` 9, `midnight-transient-crypto` 3, `midnight-onchain-runtime` 4, `midnight-coin-structure` 3, `bip32`, `bech32`, `tungstenite` (rustls), `tokio` | The official crates, to decode a contract's state and look up a notarized commitment, and (feature `native`) to build, prove and submit the notarize transaction in-process (docs/NOTARIZE.md §12). They need Rust ≥ 1.95 and build native code (aws-lc-sys, blst): cmake and a C compiler, NASM or its prebuilt objects on Windows. `--no-default-features` leaves out the in-process prover (about 32 MB of the release binary). |
| Dev env | `shell.nix` (Rust toolchain from a pinned nixpkgs, pkg-config, cmake, Vulkan, Wayland/X11, fontconfig) | `rust-version = "1.95"` in `Cargo.toml`. |

**Build note.** `gpui 0.2.2` → `zed-async-tar` → `xattr 0.2.3` uses `libc::ENOATTR`, which recent `libc` no longer exports on Linux. `vendor/xattr` patches it to `ENODATA` via `[patch.crates-io]`.

**Source layout (single crate)**

```
src/
  main.rs          app init, assets + fonts, gpui-component init, Root window
  cli.rs           command line: import, restore, backup, verify-proof, notarize
  notary.rs        Notarize: canonical snapshots, commitments, proof files, offline checks
  indexer.rs       Notarize: indexer GraphQL lookup, contract state decoding, on-chain checks
  sidecar.rs       Notarize: JSON-RPC client for the Node sidecar (overlapping calls, notifications)
  notarize.rs      Notarize: the backend boundary (Notary), settings → config, errors, records,
                   resume; the sidecar backend's process management (developer option)
  notarize_native.rs  Notarize: the default backend, in-process (feature `native`)
  native/          Notarize engine in Rust: keys, DUST sync, the notarize call, proving, submission
  notarize_ui.rs   Notarize UI: Preferences → Midnight, dialog, details tile, status bar item
  seed.rs          Notarize: wallet seed in the OS keyring, recovery phrase
  platform.rs      macOS native menu bar + inset traffic lights vs. drawn chrome elsewhere
  workspace.rs     Workspace view: state, actions/keymap, navigation, editing, selection,
                   drag & drop, reminder loop, menus, toasts, backup/restore/import, window frame
  sidebar.rs       Planify sidebar: header, filter cards / list, "On This Computer" (drop targets)
  content.rs       content header, list views, task row, inline card, toolbar, details panel, Quick Add
  board.rs         Board (kanban) view
  productivity.rs  Summary & Productivity
  preferences.rs   Preferences dialog + Quick Add/Find, New Project/Section, Shortcuts, About,
                   restore/import confirmations
  status_bar.rs    Zed-style status bar
  store.rs         domain model, SQLite + migrations, seed, reorder, reminders, backup/restore, stats
  import.rs        Planify importer (database or backup JSON)
  settings.rs      Settings (Planify schema), view ids/titles/icons
  theme.rs         Light / Dark / Dark Blue palettes, accents, component theme sync
  quick_parse.rs   natural-language parser
  ui.rs            component helpers, popover menu model
```

---

## 3. UI (Planify layout, Zed chrome)

### 3.1 Window anatomy ✅

```
┌ ⌕   Metis   ☰ ──────┬ ◧ ·········· (drag) ········ ▦ ⇅ ⋮   ─ □ ✕ ┐
│ ┌Inbox  1┐┌Today  3┐ │ 🚀 Meet Metis                               │ Task Details   ─ □ ✕
│ └────────┘└────────┘ │ description                                 │ (optional; board
│ ┌Sched. 4┐┌Labels  ┐ │ ○ Tap this task  ▤                          │  cards always use
│ └────────┘└────────┘ │   📅 Wednesday 09:00 ⏰                      │  it; window
│ On This Computer   + │ ○ Create a project ▤ 📌   ⊙ 0/1              │  controls move
│ ──────────────────── │     ○ Give it a colour and an emoji          │  here when open)
│ 🚀 Meet Metis     10 │ + Add tasks                                 │
│                      │ ▾ Tune your setup  2                   (+) │
├──────────────────────┴─────────────────────────────────────────────┤
│ ◧ ★ 1 today ⏰ 1 overdue      ◎ 2/5 done  ⤓ Local · metis.db  ☾ Dark  ⌨ F1 ⚙ │
└────────────────────────────────────────────────────────────────────┘
```

**Window chrome by platform**
- **Linux / Windows:** client-side decorations with a 1px border. You can resize from any edge. Empty header areas move the window (double-click maximises, right-click opens the window menu). There are round Planify-style minimise/maximise/close buttons and the ☰ menu.
- **macOS:** native menu bar (Metis · File · View · Help) and system traffic lights inset into the sidebar header (into the content header when the sidebar is hidden). No drawn buttons and no ☰ menu. ⚠️ Written but not yet tested on a Mac.

### 3.2 Sidebar ✅
- **Header:** Quick Find · "Metis" (drag area) · ☰ menu (Preferences, Summary & Productivity, Keyboard Shortcuts, About).
- **Filters:** coloured **cards in a 2-column grid**, or a **list** ("List View for Filters"), each with its count (Labels shows the number of labels). You pick which views show and in what order. Cards are drop targets (§4.5).
- **"On This Computer":** projects (emoji or colour dot, open count), with subprojects under a chevron. `+` creates a project. Drop tasks on a project to move them there.
- Width comes from `pane_position` (default 260px). Drag the divider or use Preferences → Sidebar.

### 3.3 Content area ✅
- **Header:** sidebar toggle · drag area · **List/Board toggle** (projects and Inbox) · sort/view menu (Show Completed, List/Board) · ⋮ (Add Task, Add Section, Summary & Productivity) · window controls.
- **Title row** (emoji or tinted icon + title) and the project description.
- **Floating `+`** opens Quick Add for the current project or view. **Empty state:** "Add Some Tasks".
- No tabs or splits (decided).

### 3.4 Task row, inline card, details panel ✅
- **Row (one line):** a priority-coloured round checkbox · title (truncated) · note and pin icons · then, right next to the title, the due chip (date, plus time if set, red when overdue, green today, ⏰ if a reminder is pending), labels, subtask progress `n/m`, and the project name (right-aligned) in cross-project views. Subtasks are indented. Rows can be dragged and selected (§4.5, §4.6).
- **Inline card** (Planify's expanding editor): title (Input) and auto-growing multi-line description (Input), then a toolbar with a **DatePicker** (calendar, Today / Tomorrow / Weekend / Next week presets, clear), **Time** menu, **Reminders** menu, **Labels**, **Priority**, **Move to** (project or section), and ⋮ (Complete, Delete). Plus **Add Subtasks**. Edits save on Enter, on blur, on collapse and when you navigate away. "Single Task Focus Mode" keeps one card open at a time.
- **Details panel** (`src/detail.rs`, Planify's `ItemSidebarView`): a 360px sheet that slides over the dimmed content when you click a card or row (click outside or press Esc to close). With "Always Show Details Sidebar" it's a fixed right column instead, holding the window controls.
  - **Top bar:** pin · ⋮ (Complete / Mark as Not Done, Move to project or section, Delete) · close.
  - **Title** in a box.
  - **Properties** tiles, two per row, each opening a menu **anchored to the tile**: under it, left-aligned in the left column and right-aligned in the right column, so it appears in the same place wherever you click (`Workspace::track_anchor` records bounds while painting, `open_menu_below` positions the menu). Menus: **Status** (click toggles), **Section**, **Date** (date presets, times, no date), **Priority** ("Priority 4: None"…), **Labels**, **Reminders**, **Deadline** (Today, Tomorrow, Next Week, In Two Weeks, End of Month, none).
  - **Description** in a box, with an expand toggle.
  - **Sub-tasks:** each sub-task is its own card: checkbox, title, and the description cut to one line (full text in a tooltip on hover). A click opens the sub-task. + opens the add dialog as a sub-task.
  - **Attachments:** list (a click opens the file, × removes it, missing files flagged). + uses the file picker, or drop files onto the box.

### 3.5 Board view ✅
Laid out like Planify's board. Per project (and Inbox), toggled with the header button, the View menu, a column's ⋮ menu or `B`, and stored in `projects.view_style`.
- **Columns** (340px, no background): one per section, plus **"No Section"** only when it has tasks, plus an "Add Section" ghost column. The header has a coloured accent bar (the project colour), the name, the open-task count and a ⋮ menu (Add Task, Add Section, List View). Each column scrolls on its own and ends with "Add tasks".
- **Cards fit their content.** Each has a square priority checkbox, the **full title** (wrapping as needed), the description cut to **one line** where it doesn't fit, and right below it a pill row:
  - a date pill ("Today, 20:00" in green, "Tomorrow, 14:00", "Nov 22, 18:00", red when overdue, ⏰ if a reminder is pending);
  - the first label as a tinted pill, then "+N" for the rest (tinted like the next label);
  - subtask progress and a pin.
- A click opens the details panel. Ctrl/Shift-click selects. Cards drag within and across columns.

### 3.6 Status bar ✅
26px, muted, top border. **Left:** sidebar toggle · "N today" · "N overdue". **Right:** **daily goal "2/5 done"** (opens Summary & Productivity) · "Local · metis.db" (opens Backups) · theme chip (cycles Light → Dark → Dark Blue) · `F1` · settings. Can be hidden.

### 3.7 Modals, popovers, toasts ✅
- One modal at a time over a dimmed backdrop. Esc goes back one Preferences page or closes the modal. Popover menus are anchored at the click point.
- Modals: **Quick Add / add dialog** (Planify's layout):
  - top right: tips (💡) and close;
  - a card with **To-do name** and **description** fields, then a toolbar: **Date** (date presets and times; shows the chosen or parsed date) · labels · priority · reminder · deadline · pin, each with a menu anchored under its button;
  - a footer with **Project → Section** (click to change), a ↳ marker naming the parent when adding a sub-task, and the blue **send** button (or Enter).
  
  Toolbar choices (`QuickDraft`) win over what's parsed from the typed text. Description, pin, deadline and reminder are applied after the task is created. With "Keep Task Properties", the draft survives "Keep Adding".
- Other modals: **Quick Find**, **New Project/Section**, **Keyboard Shortcuts**, **About**, **Summary & Productivity**, **Restore Backup** and **Import from Another App** confirmations.
- **Toasts:** completion (with Undo, if enabled), errors (8 s), reminders (15 s), others (4 s). Each toast has an id, so an older timer never closes a newer toast.
- **Selection bar** while tasks are multi-selected (§4.6).

### 3.8 Visual language ✅
- **Light**, **Dark**, **Dark Blue**, on Zed's One Light / One Dark palettes. GNOME accent colours. Font size 80–160% (GPUI rem). "Use System Settings" follows the OS light/dark preference.
- gpui-component widgets get the same palette, accent, radius and font.

### 3.9 Keyboard ✅
Single-letter keys only fire outside text inputs (`Workspace && !Input`). On macOS, `Ctrl` is `Cmd`.

| Key | Action |
|---|---|
| `A` / `P` / `S` | New task (Quick Add) / project / section |
| `M` | Toggle sidebar |
| `B` | Toggle List / Board |
| `Ctrl+F` / `Ctrl+K` | Quick Find |
| `Ctrl+,` · `F1` · `Ctrl+Q` | Preferences · Shortcuts · Quit |
| `Ctrl+H` | Home view |
| `Ctrl+I` / `T` / `U` / `L` / `P` | Inbox / Today / Scheduled / Labels / Pinboard |
| `Ctrl+1…9` · `Ctrl+PgDn/PgUp` | Nth project · next/previous project |
| `Ctrl`/`Cmd`-click · `Shift`-click | Toggle selection · select range |
| `Esc` | Close menu → back/close modal → clear selection → collapse card → close details |

⏳ Planned: command palette, task-list keyboard navigation, user `keymap.json`.

---

## 4. Functionality

### 4.1 Domain model ✅ (`src/store.rs`)

```rust
struct Project  { id, name, description, color, emoji, parent_id, child_order,
                  is_inbox, is_favorite, is_archived, collapsed, view_style /*List|Board*/ }
struct Section  { id, project_id, name, section_order, collapsed }
struct Item     { id, project_id, section_id, parent_id, content, description,
                  priority /*1..=4, 4 = none*/, due: Option<NaiveDate>, due_time: Option<NaiveTime>,
                  pinned, checked, completed_at, added_at, child_order, labels: Vec<Id>,
                  deadline: Option<NaiveDate> }
struct Label    { id, name, color }
struct Attachment { id, item_id, path }   // local file reference, not copied
struct Reminder { id, item_id, remind_at: NaiveDateTime, fired }
```

- Tables: `projects`, `sections`, `items` (`due` = `YYYY-MM-DD[THH:MM]`, `deadline`, `source_ref`), `labels`, `item_labels`, `reminders`, `auto_reminders_fired`, `attachments`. Foreign keys use `ON DELETE CASCADE`. WAL journal mode. Older databases are migrated on open (`view_style` column).
- **Inbox** is a real project. First run seeds **"Meet Metis"** (sections, priorities, dates, a timed task, labels, a pinned task, a subtask).
- `move_item` rewrites sibling order densely. Subtasks follow their parent to another project or section.

⏳ Recurrence, a change log (full undo/redo, history), trash, archive UI, favourites.

### 4.2 Views ✅

| View | Contents |
|---|---|
| **Inbox** | Inbox project (list or board) |
| **Today** | **Overdue** + due today, ordered by time |
| **Scheduled** | Two-week strip (respects "Start of the Week"; days are drop targets) + upcoming tasks grouped by day, ordered by time |
| **Labels** | Label list with counts → label view (drop to tag) |
| **Pinboard · Completed · Tomorrow · Anytime · Unlabeled · All Tasks** | Filters as in Planify |
| **Project** | List (root tasks, sections) or Board |

Tasks added from Today or Tomorrow get that date. Tasks added from a label view get that label.

⏳ Per-view sorting, month calendar, Repeating and Priority filters.

### 4.3 Tasks ✅
- Create, edit, complete (optional Undo), delete. Nested subtasks with progress. Sections, subprojects.
- Due **date and time**, priority, labels, pin, move to project/section.
- **Quick Add natural language** (`smart_date_recognition`): `today`, `tomorrow`, weekdays, `next <weekday>`, `next week`, `in N days|weeks`, **`9am`, `9:30pm`, `18:30`, `at 9`, `noon`** (a time alone means today), `p1`–`p4`, `#Project`, `@label` (created if missing).
- Quick Find across views, projects, labels, titles and descriptions.

⏳ Recurrence, Markdown rendering, attachments, duplicate / copy as text.

### 4.4 Reminders ✅
- **Explicit** (`reminders` table): at due time, 30 min before, in 30 min / 1 h, tomorrow 9:00. They're listed in the menu and the details panel, and can be removed.
- **Automatic** (Preferences → Task Settings → Reminders): for tasks with a due time, "At due time" … "3 hours before". Deduplicated per task and due time via `auto_reminders_fired`.
- A 20-second loop fires due reminders as **desktop notifications** (`notify-rust`) plus a 15-second toast, then marks them fired. Reminders more than 24 h late are skipped. If notifications fail (no D-Bus), it logs a warning and still shows the toast.

### 4.5 Drag & drop ✅
Drag a row or a board card (or the whole selection, if the item is selected). A preview shows the title and "+N".

| Drop on | Effect |
|---|---|
| root task row / board card | insert before it, in its project and section |
| section header / "Add tasks" row / board column | move into that section (end) |
| sidebar project | move to that project (no section) |
| sidebar Inbox / Today / Tomorrow / Anytime / Pinboard / Completed | move to Inbox / due today / tomorrow / clear date / pin / complete |
| Scheduled day (strip or heading) | set that due date |
| label (Labels view) | add that label |

### 4.6 Multi-select ✅
`Ctrl`/`Cmd`-click toggles, and `Shift`-click selects a range in on-screen order. A floating bar offers **Complete** (with Undo), **Date**, **Priority**, **Labels** (toggle), **Move** and **Delete**. `Esc` clears the selection.

### 4.7 Summary & Productivity ✅
Opened from the status bar goal chip, the ☰/View menu, or ⋮. It shows **Today** vs the daily goal and **This week** vs the weekly goal (Progress bars), a **streak** (consecutive days meeting the daily goal), open/overdue counts, a **BarChart** of completed tasks (7/14/30 days, today highlighted), a per-project breakdown for the week, and steppers for `daily_task_goal` / `weekly_task_goal` (defaults 5 / 25).

### 4.8 Data, backup, restore, import ✅
- DB `$XDG_DATA_HOME/metis/metis.db`, settings `$XDG_CONFIG_HOME/metis/settings.json`. Override with `METIS_DATA_DIR` / `METIS_CONFIG_DIR`. Settings are written atomically.
- **Backups:** JSON, **format v2** (adds due times, reminders, view style, provenance, deadlines, attachments). Automatic daily on first launch, plus manual. Pruned to "Backups to Keep".
- **Restore** replaces **all** tasks, so it always asks first. It accepts **Metis backups and Planify backups or databases** (`import::restore_from_planify`: clear everything, keep an empty Inbox, import the Planify data; on failure the previous data is put back from an in-memory snapshot). For a Planify file the dialog offers **Cancel**, **Import Instead** (keep current data and add the backup, with the replace/skip choice) and **Restore**. Restore is refused if the safety backup can't be written. In the app, a confirmation previews the backup's counts. On the command line, `metis restore` asks "This replaces all N existing tasks…? [y/N]" (`--yes` skips the question, and without a terminal `--yes` is required). Works from any listed backup or a file (v1 and v2). A **safety backup** of the current data is written first.
- **Backup files never overwrite each other.** Names are `metis-backup-YYYYMMDD-HHMMSS[-N].json`, created exclusively, so two backups in the same second get `-2`, `-3`, and so on. Lists and pruning sort by modification time. One transaction with a foreign-key check, so a bad file changes nothing.
- **Import from Another App** (`src/import.rs`; the app is named only in `EXTERNAL_APP_ID`, which locates its data folder). It only **adds** data, and a **safety backup** of the current data is written first (in the app and on the command line). Ways in:

  | Route | Notes |
  |---|---|
  | Backups page: **Planify on this computer** | Planify's live `database.db` (native or Flatpak path), opened **read-only** |
  | Backups page: **Planify's backup files** | Listed automatically from Planify's `backups/` folder, newest first, with date and task/project counts. Empty ones are disabled. |
  | Backups page: **Choose File…** | Any Planify backup `.json` or `database.db` anywhere on disk (uses the desktop file-picker portal) |
  | **Drag & drop** onto the window | Planify file → import confirmation. Metis backup → restore confirmation. Anything else → a message. |
  | **Command line** | `metis import [--dry-run] [--replace\|--skip-existing] <file>...` (no window or portal needed). Refuses Metis backups and points to `metis restore`. |

  Every route previews first (`import::plan`): new tasks, projects and sections, and how many tasks **already exist** and how many of those **differ** from the backup. Empty backups are refused.

  **Existing tasks: the user decides.** When a backup contains tasks that are already in Metis, the confirmation asks:
  - **Replace Existing**: update those tasks (title, description, date and time, priority, labels, pin, completion, section) to match the backup.
  - **Skip Existing**: leave them as they are and import only new tasks.
  - **Cancel**.

  With no existing tasks, a plain **Import** button is shown. The command line asks the same question on a terminal (`[r]eplace / [s]kip / [c]ancel`). Without a terminal it requires `--replace` or `--skip-existing`, and refuses otherwise.

  **How "already exists" is decided** (`find_matches`):
  - First by provenance: imported rows record `source_ref = "planify:<id>"` (projects, sections, tasks), which also survives Metis backup/restore.
  - Otherwise by name: projects by name, sections by name within the matched project, and tasks by title within the matched project. This covers data imported before provenance was recorded, or typed in by hand.
  - Matched projects and sections are reused, never duplicated.

  **Formats understood:**
  - Planify's SQLite schema (`Projects`, `Sections`, `Items`, `Labels`, `Reminders`; item labels as `;`-separated ids).
  - Planify's backup JSON (`BackupExporter`: `version`, `date`, `settings`, `sources`, `labels`, `projects`, `sections`, `items`; string ids, item `labels` as label **names**, `due` as DueDate JSON).

  **Mapping:**
  - Planify Inbox → Metis Inbox. Other projects are appended (emoji, colour, favourite, archived, Board/List, subprojects).
  - Sections. Tasks: priority 4→P1, 3→P2, 2→P3, 1→none. DueDate `date` → date + time (midnight means no time). `deadline_date` → deadline. Completion time, pinned.
  - Subtasks are linked to their parent and inherit its project and section. A subtask whose parent isn't in the file is kept as a normal task, and the summary says so.
  - Labels are merged by name. Absolute reminders are kept. Deleted and trashed rows are skipped.
  - Everything runs in one transaction: a failure changes nothing. To undo an import, restore the safety backup written just before it.
- No network access, except Notarize when it's turned on and `metis verify-proof` reading from a Midnight indexer. ⏳ Encryption at rest.

---

## 5. Preferences (Planify's dialog)

A 480×640 dialog with a list of pages and back/close buttons. Rows use gpui-component Switch and Button, plus Metis combo (popover), radio, checkbox and stepper rows.

| Page | Options | Behaviour |
|---|---|---|
| **Accounts** | Todoist, Nextcloud, CalDAV | placeholder |
| **Home View** | any filter or project | ✅ |
| **General** | Projects: Sort by, Ordered · Date and Time: Clock Format, Start of the Week, Smart Date Recognition | ✅ |
| | Run on Startup | writes/removes `~/.config/autostart/metis.desktop` (not tested on a real login) |
| | Run in Background | ⏳ saved only (needs a tray) |
| **Task Settings** | Task Completion, Default Priority, Cross Out Completed, New Task Position, Always Show Completed Sub-Tasks, Open Tasks in Sidebar View, Single Task Focus Mode, Always Show Details Sidebar | ✅ |
| | Reminders: Enabled, Automatic reminders (At due time … 3 hours before) | ✅ |
| | Task Complete Tone, Markdown, Spell Checking | ⏳ saved only |
| **Sidebar** | Show Task Count, Sidebar Width, List View for Filters, Show Status Bar, Views (show/hide + order) | ✅ |
| **Appearance** | Use System Settings, Light / Dark / Dark Blue, Accent Color, Font Size | ✅ |
| | Use System Accent Color | ⏳ saved only |
| **Calendar Events** | Show Calendar Events | placeholder |
| **Quick Add** | Save Last Selected Project, Keep Adding, Keep Task Properties | ✅ |
| **Backups** | Automatic Daily Backup, Backups to Keep, Location, Create Backup Now, **Restore** (per backup / from file), **Import from Another App** (detected database, its backup files, any file, or drag & drop) | ✅ |

Summary & Productivity goals (`daily_task_goal`, `weekly_task_goal`) are edited in that dialog, as in Planify.

---

## 6. Architecture

```
main.rs ── App: gpui_component::init, fonts, globals {Settings, Theme}, keymap, native menus
   │
   ▼
Root (gpui-component) ── Workspace (single GPUI Entity, Render)
   ├─ Store (owned; in-memory cache, write-through SQLite)
   ├─ navigation: View { Filter(id) | Project(id) | Label(id) }
   ├─ UI state: sidebar, expanded cards, detail_item, selection, menu, modal, toast
   ├─ component entities: InputState ×5 (title, description, quick add, find, name), DatePickerState
   ├─ background loops: reminders (20 s), toast timers
   └─ render → sidebar | content (list | board) + details | status bar | selection bar | modal | menu | toast
```

- **Single owner:** `Workspace` owns the `Store` and draws everything through `impl Workspace` blocks split across modules. Each mutation calls the store, then `cx.notify()`.
- **Globals:** `Settings` and `Theme`. `update_settings` saves and runs `Theme::sync` (palette, rem size, component theme).
- **Drag & drop** uses GPUI's `on_drag` / `drag_over` / `on_drop` with a `DraggedTasks` payload.
- **Platform split** in `platform.rs` (`NATIVE_CHROME`), via `cfg!`, so both code paths compile on every OS.

⏳ When it grows: split into crates, make `Store` an `Entity` with events, use `uniform_list` for long lists, move writes to a background thread.

---

## 7. Testing

- `nix-shell --run 'cargo test'`: **66 tests** (+2 ignored). None of them need the network.
  - Store: seeding, add/complete/delete, due times, subtask cascade, labels, new-task position, move/reorder, explicit and automatic reminders, backup→restore round trip, rejection of bad backups, productivity counts and streak.
  - Parser: dates, weekdays, relative dates, times, smart dates off.
  - Notarize (N0): the §2 golden vector, canonical snapshots (exact bytes, sorted keys, dates as stored, no ids or colours), random salts, pending rows, proof export and parsing, offline verification and its errors (tampering, bad hex/base64, wrong versions, bad snapshots), notarizations kept when a task is deleted. Store: notarizations survive backup → restore (v3); v2 restores keep them; damaged ones are refused.
  - Notarize (N1): commitment lookup in contract states made by the compiled notary contract (members, non-members, a key ending in `0x00` and its `0x01` neighbour), a live Preview state that isn't a notary, unknown tags, future versions and damaged states. Indexer client against a local fake server: success (query in variables), not found, GraphQL errors, HTTP 500, non-JSON, bad timestamps, connection refused. Endpoints: preprod needs a token and never shows it. `verify-proof` end to end: valid, warnings when the file disagrees with the indexer, not on-chain, exit 3 on indexer trouble, `--offline`, files without a transaction, usage errors. An ignored test (`METIS_LIVE_INDEXER=1 cargo test live_preview -- --ignored`) queries the real Preview indexer for a known transaction.
  - Planify import: a database using Planify's real schema, a backup JSON, rejection of Metis backups, detection of dropped file types, re-import detection with Skip adding nothing, Replace updating changed tasks without duplicates (subtasks stay linked), title matching for data without provenance, provenance surviving backup/restore, and the import summary text. Store: unique backup names. Restore from a Planify backup replaces everything. An ignored test (`METIS_IMPORT_SAMPLES=<dir> cargo test real_external_backups -- --ignored`) imports real Planify backups into a throwaway store and prints counts only.
- `cargo clippy --all-targets` is clean.
- **Manual UI check (headless sway + lavapipe + grim, virtual keyboard and pointer).**
  - v0.2: navigation, inline editing, Quick Add, Scheduled, Quick Find, all Preferences pages, themes, details panel, persistence.
  - v0.3: component Input and DatePicker, time and reminder menus, multi-select and bulk priority, drag-reorder, drop on Today, board view and cross-column drag, productivity dialog, Planify import (synthetic database and synthetic backup file in Planify's exact format, from the auto-list), restore with safety backup, reminder firing (toast plus graceful notification failure).
  - v0.3.1: `metis import-planify` (dry run and import) and `metis restore` refusing a Planify file, run on real Planify backups in a throwaway data directory.
  - v0.3.2: the import dialog for an already-imported backup ("5 tasks … already exist and are identical", then "1 differs" after an edit), then Replace Existing restoring the backup's priority with no duplicates. Interactive command-line prompts through a pseudo-terminal (`c`/`s`/`r` for import, `n`/`y` for restore), plus the no-terminal refusals.
  - v0.3.3: Restore dialog for a Planify backup (preview, Cancel / Import Instead / Restore), restore replacing all data plus the safety backup, and `metis restore <planify file>` with `n`/`y` and no-terminal refusal.
  - v0.3.4: one-line list rows with chips next to the title, the Labels card count, and the restyled board (column headers, pills, "+N", cropped descriptions) on a dataset shaped like real Planify data (long titles, emoji labels, times).
  - v0.3.6: Priority tile clicked at its right edge and Labels tile at its left edge, both opening menus anchored under the tile (right- and left-aligned). Sub-task + opening the new add dialog (Weekly rhythm → Writing in public, ↳ parent). Name, description and Priority 1 from the toolbar menu (anchored under the flag), sent. The new sub-task card shows a red ring, a cropped description and the full text in a tooltip.
  - v0.3.5: content-sized cards (wrapped titles, one-line descriptions, tags right below); the details sheet opening from a card with all sections (tiles, sub-task, attachments including a missing file); the Deadline tile menu updating the value; Esc closing the sheet. Store test: deadline and attachments survive backup → restore. Import test: Planify `deadline_date`.
- **Real Planify data:** the importer was run against 11 real Planify backup files, including a hand-edited "updated tasks" export. For each, the counts of tasks, due dates and labelled tasks matched the file exactly. Only counts were printed; the files were opened read-only.
- ⏳ GPUI `TestAppContext` tests. A test run on macOS.

---

## 8. Milestones

| # | Scope | Status |
|---|---|---|
| **M0** | gpui window, theme, assets, fonts, components | ✅ |
| **M1** | Planify layout + Zed chrome, modals, popovers, keymap; macOS native chrome | ✅ (command palette ⏳, macOS untested) |
| **M2** | Store, projects/sections, CRUD, completion undo | ✅ (full undo/redo ⏳) |
| **M3** | Dates and times, priority, labels, pin, subtasks, all views, details panel | ✅ (recurrence ⏳) |
| **M4** | Quick Add NL, Quick Find, drag & drop, multi-select, board view, reminders | ✅ |
| **M5** | Preferences, backups, restore, Planify import, productivity summary ✅; packaging (Flatpak/AppImage, dmg, msi) ⏳ | mostly done |

---

## 9. Decisions (2026-11-19)
1. **Component library:** gpui-component adopted, pinned to 0.5.1 (official GPUI). Moving to `gpui-pre` + gpui-component 0.10 is possible later.
2. **Details panel:** a simple right column.
3. **Multiple spaces:** no.
4. **macOS:** native menu bar with inset traffic lights.
5. **Content area:** unchanged (no tabs/splits).

## 10. Known limitations and next steps
- The gpui-component 0.5.1 calendar always starts weeks on Sunday. The Scheduled strip respects the setting.
- macOS chrome is untested. Linux/Wayland is the only platform tried so far.
- Re-import matching by title can mistake two different tasks with the same title in the same project for one another. The confirmation shows the counts, so the user can Cancel or Skip.
- Not tried in the headless setup: dropping files from a real file manager (onto the window or onto Attachments), and the portal file picker ("Choose File…", "Restore from File…", the Attachments +). All are expected to work on a normal GNOME/KDE desktop.
- GPUI 0.2.2 doesn't reliably draw "…" on single-line truncated text inside columns, so board descriptions are cut at the card edge instead of ending in "…".
- Tooltips (e.g. a sub-task's full description) open near the mouse pointer, as GPUI places them, rather than anchored under the card as in Planify. Near the panel's left edge they can be partly cut off.
- The add dialog's Date menu offers presets and fixed times. Planify's popover also has a typed-date field, a calendar and repeat rules (the inline card and details panel use the gpui-component calendar).
- Attachments store a path only. Moving or deleting the file breaks the link, and the panel marks it as missing.
- Next: recurrence, Markdown descriptions, command palette, keyboard navigation in lists, packaging, and possibly the move to gpui-component 0.10 / `gpui-pre`.

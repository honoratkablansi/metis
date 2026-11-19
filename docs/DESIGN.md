# Metis: Design Document

> Your light private project management system.
> **Layout, features and preferences modelled on [Planify](https://github.com/alainm23/planify). Window chrome (side panel, header, status bar) modelled on [Zed](https://github.com/zed-industries/zed).**
> Stack: Rust + GPUI. Local-first and private. No network sync in v1.

Status: v0.3 (2026-11-19), branch `feat/gpui-component` (built on
`feat/gpui-planify-layout`). v0.3 adopts gpui-component, clears M4, and adds
restore, Planify import and the productivity summary. Items marked ✅ are built and were checked
by hand in a headless session. ⏳ marks planned work.

---

## 1. Goals and non-goals

**Goals**
- A fast, keyboard-first desktop task manager that **looks and is arranged like Planify**, drawn with Zed's flat, dense chrome.
- Feature parity with Planify's core, which is the minimum a task manager must do (§4).
- **The same Preferences dialog as Planify**: the same pages, options, wording and defaults (§5).
- Local-first and private: one SQLite file on disk, no account, no telemetry, no network calls.
- Light: starts quickly and stays idle at near-zero CPU.

**Non-goals (v1)**
- Cloud sync (Todoist / Nextcloud / CalDAV). The Accounts page exists only as a placeholder.
- Collaboration and sharing.
- Midnight / blockchain integration (deliberately deferred).
- Mobile.

---

## 2. Stack decisions

| Concern | Choice | Notes |
|---|---|---|
| UI framework | `gpui = "=0.2.2"` (crates.io) | Official upstream, version pinned. |
| Components | **`gpui-component = "=0.5.1"`**: Input (single and multi-line), DatePicker/Calendar, Switch, Button, BarChart, Progress, Root | 0.5.1 is the last release built on official `gpui 0.2.x`. 0.6+ moved to the `gpui-pre` fork (a Zed snapshot); moving there would mean porting the whole app. Its theme is synced to the Metis palette (`Theme::apply_to_components`). |
| Own helpers | `src/ui.rs`: icon button, radio/checkbox indicators, preference row/group, stepper, popover menu | Modelled on Zed's `ui` crate, for things gpui-component styles differently. |
| Notifications | `notify-rust` | Desktop notifications for reminders, plus an in-app toast. |
| Storage | SQLite via `rusqlite` (bundled) | The whole dataset is cached in memory and every write goes straight to SQLite. |
| Dates | `chrono` + a hand-written natural-language parser (`src/quick_parse.rs`) | |
| Settings | `serde` JSON at `$XDG_CONFIG_HOME/metis/settings.json` | Mirrors Planify's GSettings schema. Missing keys fall back to Planify's defaults. |
| Icons | Lucide (ISC), embedded with `rust-embed` | `assets/icons/` |
| UI font | IBM Plex Sans (OFL), bundled | Zed's UI typeface. GPUI doesn't render bold for variable system fonts such as Adwaita Sans. |
| Dev env | `shell.nix` (pkg-config, Vulkan, Wayland/X11, fontconfig, rustfmt, clippy) | |

**Build note.** `gpui 0.2.2` → `zed-async-tar` → `xattr 0.2.3` uses
`libc::ENOATTR`, which recent `libc` no longer exports on Linux.
`vendor/xattr` is a copy of that crate, patched to use `ENODATA` on
Linux/Android and wired in through `[patch.crates-io]`.

**Source layout (single crate)**

```
src/
  main.rs          app init, assets + fonts, key bindings, window (client-side decorations)
  workspace.rs     Workspace view: state, actions/keymap, navigation, editing, selection,
                   drag & drop, reminders loop, menus, toasts, backups/restore/import, window frame
  platform.rs      macOS native menu bar + inset traffic lights vs. drawn chrome elsewhere
  board.rs         Board (kanban) view
  productivity.rs  Summary & Productivity dialog
  import.rs        Planify importer (database or backup JSON) (+ unit tests)
  sidebar.rs       Planify sidebar: header, filter cards / list, "On This Computer"
  content.rs       content header, all views, task row, inline task card, details panel, Quick Add submit
  preferences.rs   Preferences dialog (all pages) + Quick Add, Quick Find, New Project/Section,
                   Keyboard Shortcuts, About modals
  status_bar.rs    Zed-style status bar
  store.rs         domain model + SQLite + seed data + JSON backup (+ unit tests)
  settings.rs      Settings (Planify schema), view ids/titles/icons
  theme.rs         Light / Dark / Dark Blue palettes, accents, priority & filter colours
  quick_parse.rs   natural-language parser (+ unit tests)
  ui.rs            component helpers, popover menu model
```

---

## 3. UI (Planify layout, Zed chrome)

### 3.1 Window anatomy ✅

```
┌ ⌕   Metis   ☰ ──────┬ ◧ ·········· (drag) ·········· ⇅ ⋮   ─ □ ✕ ┐
│ ┌Inbox  1┐┌Today  3┐ │ 🚀 Meet Metis                               │ Task Details   ─ □ ✕
│ └────────┘└────────┘ │ description                                 │ (optional;
│ ┌Sched. 4┐┌Labels  ┐ │ ○ Tap this task  ▤                          │  window controls
│ └────────┘└────────┘ │   📅 Tomorrow                                │  move here when
│ On This Computer   + │ ○ Create a project ▤ 📌   ⊙ 0/1              │  it is open)
│ ──────────────────── │     ○ Give it a colour and an emoji          │
│ 🚀 Meet Metis     10 │ + Add tasks                                 │
│                      │ ▾ Tune your setup  2                        │
│                      │ ─────────────────────────────────────  (+) │
├──────────────────────┴─────────────────────────────────────────────┤
│ ◧ ★ 1 today ⏰ 1 overdue            ⤓ Local · metis.db  ☾ Dark  ⌨ F1 ⚙ │
└────────────────────────────────────────────────────────────────────┘
```

- **Client-side decorations** with a 1px border. You can resize from any edge. The empty header areas move the window (double-click maximises, right-click opens the window menu). The round minimise/maximise/close buttons follow Planify. If the compositor forces server-side decorations, these buttons are hidden.

### 3.2 Sidebar ✅ (Planify's `Layouts/Sidebar.vala`)
- **Header:** Quick Find button · "Metis" title (also a drag area) · ☰ menu (Preferences `Ctrl+,`, Keyboard Shortcuts `F1`, About).
- **Filters:** Planify's coloured **cards in a 2-column grid** (icon, title, count), or a **compact list** when "List View for Filters" is on. You choose which views show and in what order (Preferences → Sidebar).
- **"On This Computer":** projects with an emoji or colour dot and an open-task count. Subprojects sit behind a chevron. `+` creates a project.
- Width comes from `pane_position` (default 260px). Drag the divider (as in Zed's dock resize) or use Preferences → Sidebar.

### 3.3 Content area ✅
- **Header:** sidebar toggle · drag area · sort/view menu (Show Completed Tasks) · ⋮ menu (Add Task, Add Section) · window controls.
- **Title row:** emoji or tinted view icon + bold title. Projects also show their description.
- **Floating `+` button** (Planify) opens Quick Add for the current project or view.
- **Empty state:** large check icon, "Add Some Tasks", "Press 'a' to create a new task".

### 3.4 Task row and editors ✅
- **Row:** a round checkbox ringed in the priority colour (P1 red, P2 orange, P3 blue, P4 muted). Next to the title: a note icon if there's a description and a pin icon if pinned. A meta line shows the due chip (red when overdue, green for today), subtask progress `n/m`, label chips, and the project name in cross-project views. Subtasks are indented.
- **Inline card** (Planify's expanding editor): editable title and description, then a toolbar with a **Date** menu (Today / Tomorrow / This Weekend / Next Week / No Date), **Labels** (toggle checklist), **Priority** flag menu, **Move to** project, and ⋮ (Complete, Delete). Plus **Add Subtasks**. Edits are saved on Enter, on collapse (Esc) and when you navigate away.
- **Details sidebar:** the right-hand panel used when "Open Tasks in Sidebar View" or "Always Show Details Sidebar" is on. It shows title, description, project, date, priority, labels, the date added (respecting the clock format) and the same toolbar.
- **"Single Task Focus Mode"** limits the inline editor to one card at a time.

### 3.5 Status bar ✅ (Zed `StatusBar` style)
26px tall, small muted text, 1px top border.
- **Left:** sidebar toggle · "N today" (opens Today) · "N overdue" in red.
- **Right:** "Local · metis.db" (opens Backups) · theme chip (cycles Light → Dark → Dark Blue) · `F1` shortcuts · settings gear.
- It can be hidden (Preferences → Sidebar → Show Status Bar).

### 3.6 Modals and popovers ✅
One modal at a time over a dimmed backdrop. Esc goes back one Preferences page, or closes the modal. Popover menus are anchored at the click point and snapped to the window.
- **Quick Add:** live preview chips for the date, priority, labels and an unknown `#project`. The footer shows the target project / section / parent task.
- **Quick Find:** searches views, projects, labels and task titles/descriptions. Enter opens the first result.
- **New Project** (name + colour), **New Section**, **Keyboard Shortcuts**, **About**.

### 3.7 Visual language ✅
- Three styles, as in Planify: **Light**, **Dark** and **Dark Blue**. They're built on Zed's One Light / One Dark palettes: flat panels, 1px borders, muted secondary text, and shadows only on elevated surfaces.
- Accent colours from GNOME's set (Blue, Teal, Green, Yellow, Orange, Red, Pink, Purple, Slate).
- **Font size** scales the GPUI rem (80–160%).
- "Use System Settings" follows the OS light/dark preference via `window.appearance()` and reacts to changes.

### 3.8 Keyboard ✅ (Planify's `shortcuts.ui`)
Single-letter keys only fire outside text inputs (`Workspace && !TextInput`).

| Key | Action |
|---|---|
| `A` | New task (Quick Add) |
| `P` | New project |
| `S` | New section in the current project |
| `M` | Toggle sidebar |
| `Ctrl+F` / `Ctrl+K` | Quick Find |
| `Ctrl+,` | Preferences |
| `F1` | Keyboard shortcuts |
| `Ctrl+Q` | Quit |
| `Ctrl+H` | Home view |
| `Ctrl+I` / `Ctrl+T` / `Ctrl+U` / `Ctrl+L` / `Ctrl+P` | Inbox / Today / Scheduled / Labels / Pinboard |
| `Ctrl+1…9` | Nth project |
| `Ctrl+PgDn` / `Ctrl+PgUp` | Next / previous project |
| `Esc` | Close menu → back/close modal → collapse card → close details |
| In inputs | `Enter` save/submit, `Esc` cancel, `Ctrl+A/C/X/V`, `Home`/`End`, arrows, `Shift+arrows` |

⏳ Planned: a Zed-style command palette, task-list keyboard navigation (move up/down, `1`–`4` for priority, `Tab` to indent), and a user `keymap.json`.

---

## 4. Functionality (the Planify part)

### 4.1 Domain model ✅ (`src/store.rs`)

```rust
struct Project { id, name, description, color, emoji, parent_id: Option<Id>, child_order,
                 is_inbox, is_favorite, is_archived, collapsed }
struct Section { id, project_id, name, section_order, collapsed }
struct Item    { id, project_id, section_id: Option<Id>, parent_id: Option<Id>, content,
                 description, priority /*1..=4, 4 = none*/, due: Option<NaiveDate>, pinned,
                 checked, completed_at, added_at, child_order, labels: Vec<Id> }
struct Label   { id, name, color }
```

- SQLite tables: `projects`, `sections`, `items`, `labels`, `item_labels`. Foreign keys use `ON DELETE CASCADE`, so deleting a task deletes its subtasks. WAL journal mode.
- **Inbox** is a real project (`is_inbox = 1`).
- First run seeds an Inbox task, a **"Meet Metis"** project with two sections, sample priorities, dates, labels, a pinned task and a subtask (the counterpart of Planify's "Meet Planify"), and the labels `work` / `home` / `errand`.
- New tasks go to the start or end of the list (Preferences → New Task Position).

⏳ Planned: due times and deadlines, recurrence, reminders, attachments, an `ObjectEvent` change log (full undo/redo and history), soft delete/trash, project archiving UI, favourites, drag-to-reorder.

### 4.2 Views ✅

| View | Contents |
|---|---|
| **Inbox** | Inbox project: its tasks, then sections |
| **Today** | **Overdue** group + due today |
| **Scheduled** | Week strip (respects "Start of the Week", dot = tasks due) + upcoming tasks grouped by day |
| **Labels** | Label list with counts → label view |
| **Pinboard** | Pinned tasks |
| **Completed** | Completed tasks, newest first |
| **Tomorrow / Anytime / Unlabeled / All Tasks** | Filters as in Planify |
| **Project** | Root tasks, "Add tasks", then collapsible sections |

Tasks added from Today or Tomorrow get that date. Tasks added from a label view get that label.

⏳ Planned: Board (kanban) view, per-view sorting, drag & drop, multi-select, a month calendar in Scheduled, Repeating and Priority filters.

### 4.3 Task capabilities

- ✅ Create, edit (title and description), complete with an optional **Undo** toast, delete
- ✅ Subtasks (nested), with progress `n/m` on the parent
- ✅ Sections, subprojects (shown in the sidebar)
- ✅ Due date (date only), priority P1–P4, labels, pin, move between projects
- ✅ **Quick Add natural language** (`smart_date_recognition`):
  `today`/`tod`, `tomorrow`/`tmr`, weekday names (next occurrence), `next <weekday>`, `next week`, `in N days|weeks`, `p1`–`p4`, `#Project`, `@label` (created if missing). Covered by unit tests.
- ✅ Search (Quick Find) across titles and descriptions
- ⏳ Due times, recurrence, reminders/notifications, multi-line Markdown descriptions, attachments, duplicate / copy as text, productivity summary

### 4.4 Data and privacy ✅
- DB: `$XDG_DATA_HOME/metis/metis.db`. Settings: `$XDG_CONFIG_HOME/metis/settings.json`. Override both with `METIS_DATA_DIR` / `METIS_CONFIG_DIR`, which tests and headless runs use.
- Settings are written to a temp file and then renamed, so a crash never leaves a half-written file.
- **Backups:** a JSON export of all projects, sections, items and labels to `$XDG_DATA_HOME/metis/backups/` (or a custom folder). One runs automatically on the first launch of each day, and old ones are pruned to "Backups to Keep".
- No network access.
- ⏳ Restore from backup, import from Planify, encryption at rest.

---

## 5. Preferences (Planify's dialog) ✅ UI, mixed behaviour

A 480×640 dialog with a list of pages. Each page has a back button and a close button. Options are grouped in rounded boxes with switch, combo (popover), radio, checkbox and stepper rows.

| Page | Options | Behaviour |
|---|---|---|
| **Accounts** | Todoist, Nextcloud, CalDAV | placeholder ("local-only") |
| **Home View** | any filter or project | ✅ |
| **General** | Projects: Sort by (Custom / Alphabetically), Ordered (Asc / Desc) | ✅ |
| | DE Integration: Run on Startup | writes/removes `~/.config/autostart/metis.desktop` (not yet tested on a real login) |
| | Run in Background | ⏳ saved only (needs a tray) |
| | Date and Time: Clock Format, Start of the Week, Smart Date Recognition | ✅ |
| **Task Settings** | Task Completion (Instantly / with Undo), Default Priority, Cross Out Completed Tasks, New Task Position, Always Show Completed Sub-Tasks, Open Tasks in Sidebar View, Single Task Focus Mode, Always Show Details Sidebar | ✅ |
| | Task Complete Tone, Enable Markdown Formatting, Enable Spell Checking | ⏳ saved only |
| | Reminders: Enabled, Automatic reminders (At due time … 3 hours before) | ⏳ saved only |
| **Sidebar** | Show Task Count, Sidebar Width, List View for Filters, Show Status Bar (Metis), Views (show/hide + order) | ✅ |
| **Appearance** | Use System Settings, Light / Dark / Dark Blue, Accent Color, Font Size | ✅ |
| | Use System Accent Color | ⏳ saved only |
| **Calendar Events** | Show Calendar Events | placeholder |
| **Quick Add** | Save Last Selected Project, Keep Adding, Keep Task Properties | ✅ |
| **Backups** | Automatic Daily Backup, Backups to Keep, Backup Location, Create Backup Now, Recent Backups | ✅ |

---

## 6. Architecture (as built)

```
main.rs ── App: assets/fonts, globals {Settings, Theme}, key bindings, window
   │
   ▼
Workspace (single GPUI Entity, Render)
   ├─ Store (owned; in-memory Vec cache, write-through SQLite)
   ├─ navigation: View { Filter(id) | Project(id) | Label(id) }
   ├─ UI state: sidebar_open, expanded cards, detail_item, menu, modal, toast
   ├─ TextInput entities: title, description, quick add, find, name
   └─ render → sidebar.rs | content.rs (+ details) | status_bar.rs | modal | menu | toast
```

- **Single owner.** `Workspace` owns the `Store` and draws everything through `impl Workspace` blocks split across modules. There's no cross-entity event plumbing. Each mutation calls the store, then `cx.notify()`.
- **Globals.** `Settings` and `Theme` are GPUI globals. `Workspace::update_settings` changes them, saves to disk and runs `Theme::sync` (palette + rem size + refresh).
- **Write-through store.** Each mutation runs SQL and then reloads the cache. This is simple and fast at personal-task scale.
- **Async.** Used only for timers (dismissing the toast). DB I/O is synchronous.

⏳ When the data or the views grow: split into crates (`store`, `ui`, `workspace`), make `Store` an `Entity` with `EventEmitter`, use `uniform_list` for long lists, move writes to a background thread, and adopt Zed's `Dock`/`Panel` model for the details panel and future panels.

---

## 7. Testing

- `nix-shell --run 'cargo test'`: 19 tests. Store (seeding, add/complete/delete, due times, subtask cascade, labels, new-task position, move/reorder, explicit and automatic reminders, backup→restore round trip, rejection of bad backups, productivity counts and streak), parser (dates, weekdays, relative dates, times, smart dates off), and Planify import (a database using Planify's real schema, and a backup JSON).
- `cargo clippy --all-targets` is clean.
- **Manual UI check (headless):** headless sway + lavapipe (software Vulkan) + grim screenshots, with a persistent virtual keyboard and pointer for input. Checked: navigation, inline card editing (title/priority/date), Quick Add parsing and submit, Scheduled grouping, completion toast, Quick Find, every Preferences page, theme switching, list view for filters, details sidebar, and data/settings surviving a restart.
- ⏳ GPUI `TestAppContext` tests for workspace behaviour.

---

## 8. Milestones

| # | Scope | Status |
|---|---|---|
| **M0** | gpui window, theme, assets, fonts, component helpers | ✅ |
| **M1** | Planify layout + Zed chrome: sidebar, header, window controls/resize, status bar, modals, popovers, keymap | ✅ (command palette ⏳) |
| **M2** | Store + SQLite, Inbox, projects/sections, create/edit/complete/delete, completion undo | ✅ (full undo/redo ⏳) |
| **M3** | Dates, priority, labels, pin, subtasks; Today/Scheduled/Labels/Pinboard/Completed + filters; details sidebar | ✅ (times, recurrence ⏳) |
| **M4** | Quick Add NL (now with times), Quick Find, drag & drop, multi-select with bulk actions, board view, reminders (explicit + automatic, desktop notifications) | ✅ |
| **M5** | Preferences, backups, restore from backup, import from Planify, productivity summary ✅; packaging (Flatpak/AppImage, dmg, msi) ⏳ | mostly done |

---

## 9. Decisions (2026-11-19)
1. **Component library:** gpui-component **adopted**, pinned to 0.5.1 (official GPUI). Porting to `gpui-pre` + gpui-component 0.10 is possible later.
2. **Details panel:** stays a **simple right column** (no Zed dock model). Board cards always open in it.
3. **Multiple "spaces":** **no**. One database.
4. **macOS:** **native menu bar with inset traffic lights**. No drawn window buttons and no ☰ menu there. Linux/Windows keep client-side decorations and Planify-style buttons. Not yet tested on a Mac.
5. **Content area:** stays as it is (no tabs/splits).

## 10. v0.3 features

### Drag & drop
Tasks (or the whole multi-selection) can be dragged by their row or board card. A preview shows the title and "+N".

| Drop on | Effect |
|---|---|
| a root task row / board card | insert before it, in its project and section |
| a section header / "Add tasks" row / board column | move into that section (at the end) |
| a project in the sidebar | move to that project (no section) |
| Inbox / Today / Tomorrow / Anytime / Pinboard / Completed (sidebar) | move to Inbox / due today / tomorrow / clear date / pin / complete |
| a day in Scheduled's two-week strip or a day heading | set that due date |
| a label (Labels view) | add that label |

Sibling order is rewritten densely (`Store::move_item`), and subtasks follow their parent across projects.

### Multi-select
`Ctrl`/`Cmd`-click toggles, `Shift`-click selects a range in on-screen order. A floating Zed-style bar offers Complete (with Undo), Date, Priority, Labels (toggle), Move and Delete. `Esc` clears the selection.

### Board view
Per project (and Inbox), toggled with the header button, the View menu or `B`, and stored in `projects.view_style`. Columns are "No Section" plus each section, and an "Add Section" ghost column. Planify's Board setting is kept on import.

### Due times and reminders
- Due dates can have a time (`items.due` = `YYYY-MM-DD[THH:MM]`). The toolbar has a calendar **DatePicker** (presets: Today, Tomorrow, Weekend, Next week), a **Time** menu and a **Reminders** menu.
- Quick Add understands `9am`, `9:30pm`, `18:30`, `at 9`, `noon` (a time alone means today).
- Reminders: explicit (`reminders` table; at due time, 30 min before, in 30 min / 1 h, tomorrow 9:00) and **automatic** (Preferences → Task Settings → Reminders: "At due time" … "3 hours before"; deduplicated via `auto_reminders_fired`). A 20-second loop fires due reminders as desktop notifications (`notify-rust`) plus a 15-second in-app toast. Reminders more than 24 h late are skipped.

### Restore from backup
Backup format v2 (adds due times, reminders, view style; v1 still restores). Restore is offered per backup and from a file. A confirmation dialog previews the counts. A safety backup of the current data is written first. The restore runs in one transaction with a foreign-key check, so a bad file changes nothing.

### Import from Planify
Reads Planify's SQLite database **read-only** (native or Flatpak path, auto-detected) or a Planify backup JSON. Mapping: Planify Inbox → Metis Inbox; other projects are appended (emoji, colour, favourite, archived, Board/List, subprojects); sections; tasks (Planify priority 4→P1 … 1→none; DueDate JSON → date + time, with midnight meaning no time; completion time; pinned; subtasks inherit the parent's section); labels merged by name; absolute reminders. Deleted and trashed rows are skipped. Everything happens in one transaction. A confirmation dialog previews the counts.

### Summary & Productivity
Opened from the status bar goal chip ("2/5 done"), the ☰ / View menu, or the ⋮ menu. It shows Today vs daily goal and This week vs weekly goal (Progress bars), a streak (consecutive days meeting the daily goal), open/overdue counts, a completed-tasks **BarChart** (7/14/30 days, today highlighted), a per-project breakdown for the week, and goal steppers (`daily_task_goal`, `weekly_task_goal`, defaults 5 / 25).

### Known limitations
- The gpui-component 0.5.1 calendar always starts weeks on Sunday. The Scheduled strip respects the setting.
- macOS chrome is written but untested (built and tested on Linux/Wayland only).
- Recurrence, Markdown rendering and the remaining "saved only" preferences are still to do.

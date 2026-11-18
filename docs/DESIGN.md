# Metis: Design Document

> Your light private project management system.
> **UI shell modelled on [Zed](https://github.com/zed-industries/zed). Feature baseline modelled on [Planify](https://github.com/alainm23/planify).**
> Stack: Rust + GPUI. Local-first and private. No network sync in v1.

Status: draft v0.1 (2026-11-18)

> **Update (same day):** the first implementation follows **Planify's layout**
> (sidebar with filter cards and "On This Computer", content header with the
> window controls, floating `+`, inline task cards, optional details sidebar)
> and **Planify's full Preferences dialog**, drawn with Zed's chrome and a Zed
> status bar. It uses **one SQLite store plus a single `Workspace` view**
> instead of the multi-crate dock/panel architecture sketched below. Zed-style
> docks, the command palette and tabs/splits are still future work. See
> `README.md` for what works today.

---

## 1. Goals and non-goals

**Goals**
- A fast, keyboard-first desktop task manager whose window chrome (title bar, side panel, status bar, command palette) looks and behaves like Zed.
- Feature parity with Planify's core, which is the minimum a task manager must do (§4).
- Local-first and private: one SQLite file on disk, no account, no telemetry.
- Light: starts in under 200 ms and stays idle at near-zero CPU.

**Non-goals (v1)**
- Cloud sync (Todoist / CalDAV / Nextcloud). The data model keeps `source_id` / `sync_id` fields so sync can be added later.
- Collaboration and sharing.
- Midnight / blockchain integration (deliberately deferred).
- Mobile.

---

## 2. Stack decisions

| Concern | Choice | Notes |
|---|---|---|
| UI framework | `gpui = "0.2.2"` (crates.io, published from the Zed repo) | Official upstream. Pin the exact version. |
| Components | **Our own `metis_ui` crate**, ported in spirit from Zed's `crates/ui` (Button, IconButton, Label, Icon, ListItem, ContextMenu, Tooltip, Divider, Indicator) | `gpui-component 0.10` depends on a fork (`gpui-pre =0.3.12`), not `gpui`. Mixing them would split the ecosystem, so we avoid it unless we find we need its heavy widgets (date picker, rich text). Re-evaluate at M2. |
| Storage | SQLite via `rusqlite` (bundled), migrations in code | Same shape as Planify's `Database.vala`. |
| Async | GPUI's executor (`cx.background_spawn`) | DB writes run off the UI thread. |
| Dates | `jiff` or `chrono` + a hand-written natural-language parser for quick-add | |
| Notifications | `notify-rust` (Linux/macOS/Windows) | Used for reminders. |
| Settings, keymap, themes | JSON files in `~/.config/metis/`, Zed-compatible format where practical | `settings.json`, `keymap.json`, `themes/*.json` |

**Workspace layout**

```
metis/
  Cargo.toml              # workspace
  crates/
    metis/                # binary: app init, menus, actions, window
    workspace/            # Workspace, Dock, Panel trait, StatusBar, TitleBar, ModalLayer
    metis_ui/             # component library (Zed-ui-style)
    theme/                # theme registry, colours, one dark + one light theme
    store/                # domain model + SQLite repository + change events
    views/                # Inbox/Today/Scheduled/Project/Label/Filter views
    command_palette/      # palette + quick find
    quick_add/            # quick-add modal + NL date parser
```

---

## 3. UI shell (the Zed part)

Reference code in Zed: `crates/title_bar/src/title_bar.rs`, `crates/workspace/src/{workspace.rs, dock.rs, status_bar.rs, modal_layer.rs, pane.rs}`, `crates/command_palette`, `crates/ui/src/components`.

### 3.1 Window anatomy

```
┌──────────────────────────────────────────────────────────────────────────┐
│ ☰  Metis ▾ │ Work / Q4 Launch ▾                 ⌕ Search   ⚙  ●  ─ □ ✕  │ ← Title bar (client-side, 34px)
├────────────┬─────────────────────────────────────────────┬───────────────┤
│ ▸ Inbox  12│  Today                       ≡ List ▾  ⋯     │ Task detail    │
│ ▸ Today   4│ ─────────────────────────────────────────── │ (right dock,   │
│ ▸ Scheduled│  ○ Write design doc        P1  #work  Today │  optional)     │
│ ▸ Pinned   │  ○ Review PR               P2         Today │               │
│ ▸ Labels   │    └ ○ check tests                          │  Title         │
│ ▸ Completed│  ── Overdue ─────────────────────────────── │  Description   │
│            │  ○ Pay invoice             P1        Nov 15 │  Due · Repeat  │
│ PROJECTS  +│                                             │  Priority      │
│ ▾ ● Work   │  + Add task                                 │  Labels        │
│     Q4 …   │                                             │  Reminders     │
│ ▸ ● Home   │                                             │  Subtasks      │
│            │                                             │               │
│ FILTERS   +│                                             │               │
├────────────┴─────────────────────────────────────────────┴───────────────┤
│ ◧  ✓ 4 due today  ⚠ 1 overdue            Saved · Local     ⌘K  ◨  ◫ │ ← Status bar (26px)
└──────────────────────────────────────────────────────────────────────────┘
```

### 3.2 Title bar, after Zed's `TitleBar`
- Client-side decorations on Linux (Wayland/X11) and Windows. On macOS the native traffic lights sit inset, as in Zed's `platform_titlebar`.
- **Left:** application menu (☰ on Linux/Windows, like Zed's `application_menu.rs`; native menu bar on macOS), then a **workspace switcher** (the database/"space", similar to Zed's project name), then a **breadcrumb** of the active view (`Project / Section`) that opens a picker when clicked (like Zed's recent-projects popover).
- **Right:** search trigger (opens Quick Find), sync/save indicator, settings, window controls.
- Height 34px, uses `title_bar.background` from the theme, and is draggable everywhere that isn't a button.

### 3.3 Docks and panels, after Zed's `Dock` and `Panel` trait
- Three docks: **left**, **right**, **bottom**, each holding one or more `Panel`s. They can be resized by dragging, and the size is saved per panel.
- We port Zed's `Panel` trait in a slimmed-down form: `persistent_name`, `position`, `size`, `icon`, `toggle_action`, `activation_priority`.
- Panels in v1:
  | Panel | Default dock | Toggle |
  |---|---|---|
  | **Navigator** (sidebar) | left | `ctrl-b` |
  | **Task Detail** | right | `ctrl-alt-b` / `space` on a selected task |
  | **Activity / History** (later) | bottom | `ctrl-j` |
- The **centre** is a pane showing the active view. v1 has a single pane. Tabs and splits (Zed's `pane_group`) can come later, e.g. Today next to a project.

### 3.4 Navigator panel (the side panel)
Planify's sidebar content, drawn in Zed's project-panel style: dense 24px rows, indent guides, chevron disclosure, hover and selected states from the theme, full keyboard navigation (`up/down`, `left/right` to collapse/expand, `enter` to open, `F2` to rename).

Sections:
1. **Views:** Inbox, Today, Scheduled, Pinned, Labels, Completed, each with a count badge. Users can reorder or hide them (Planify allows this).
2. **Favourites:** projects marked favourite.
3. **Projects:** a tree (projects with subprojects) showing a colour dot or emoji and a progress ring. Drag to reorder or nest. `+` opens a new project.
4. **Filters:** saved filters (priority, label, date range, Repeating, Unlabelled, Anytime, Tomorrow), like the filter set in Planify's `core/Objects/Filters`.
5. Archived projects sit behind a "Show archived" toggle.

### 3.5 Status bar, after Zed's `StatusBar` + `StatusItemView`
- A left and a right item group. Each item implements a `StatusItemView` trait and can be hidden from its right-click menu (Zed's `HideStatusItem`).
- **Left:** left-dock toggle button, a "N due today" summary, an overdue warning (clicking it opens Scheduled → Overdue), and a progress readout for the current view (`3/8 done`).
- **Right:** save state (`Saved · Local`), active filter or sort chip, command palette hint (`⌘K`), right-dock and bottom-dock toggle buttons.
- Height 26px, small text (`LabelSize::Small`), muted colours, and no borders except a top 1px divider.

### 3.6 Modal layer
Like Zed's `ModalLayer`: one modal at a time, centred near the top, dismissed with `esc`.
- **Command palette** (`ctrl-shift-p` / `cmd-shift-p`): fuzzy-searches every registered action and shows its key binding, like Zed's `command_palette`.
- **Quick Find** (`ctrl-p` / `cmd-k`): fuzzy search across tasks, projects, labels and filters, like Planify's QuickFind and Zed's file finder.
- **Quick Add** (`ctrl-n` / `q`): a one-line task entry with natural-language parsing (§4.3).
- Pickers: date, project, label, priority.

### 3.7 Visual language
- Zed defaults: an "One Dark"-style dark theme plus a light theme. Fonts: system UI font for the interface and an optional monospace font for counts and dates. Base text 14px; small text 12px.
- Theme tokens follow Zed's theme schema names (`background`, `surface.background`, `elevated_surface.background`, `border`, `border.variant`, `text`, `text.muted`, `element.hover`, `element.selected`, `status_bar.background`, `title_bar.background`, `panel.background`, accents). Zed themes can then be adapted with little work.
- Priorities use theme status colours (P1 error, P2 warning, P3 info, P4 muted), matching how Planify maps priorities to colours.
- Keep it minimal: no shadows except on elevated surfaces (modals and popovers), 4px corner radius, and icons from a single set (Lucide, like Zed).

### 3.8 Keyboard model
Everything goes through GPUI **actions** with **key contexts** (`Workspace`, `Navigator`, `TaskList`, `TaskDetail`, `QuickAdd`), as in Zed. Default keymap:

| Action | Linux/Win | macOS |
|---|---|---|
| Command palette | `ctrl-shift-p` | `cmd-shift-p` |
| Quick find | `ctrl-p` | `cmd-p` |
| Quick add | `ctrl-n` | `cmd-n` |
| Toggle left / right dock | `ctrl-b` / `ctrl-alt-b` | `cmd-b` / `cmd-alt-b` |
| Go to Inbox / Today / Scheduled | `g i` / `g t` / `g s` | same |
| Complete task | `ctrl-enter` / `x` | `cmd-enter` / `x` |
| Edit task | `enter` | `enter` |
| Set priority 1–4 | `1`–`4` in TaskList | same |
| Set due date | `t` (opens date picker) | same |
| Move task | `m` (opens project picker) | same |
| Indent / outdent (subtask) | `tab` / `shift-tab` | same |
| Delete | `delete` | `cmd-backspace` |
| Undo / redo | `ctrl-z` / `ctrl-shift-z` | `cmd-z` / `cmd-shift-z` |

Users can override any binding in `~/.config/metis/keymap.json`.

---

## 4. Functionality (the Planify part)

Reference code in Planify: `core/Objects/*`, `core/Objects/Filters/*`, `core/Services/Database.vala`, `src/Views/*`, `src/Dialogs/QuickAdd.vala`.

### 4.1 Domain model

```rust
struct Project  { id, name, description, color, emoji, icon_style /*progress|emoji*/,
                  parent_id: Option<Id>, child_order, is_inbox, is_favorite, is_archived,
                  collapsed, view_style /*List|Board*/, sort_by, sort_order, show_completed,
                  source_id, sync_id /* reserved for future sync */ }
struct Section  { id, project_id, name, description, section_order, collapsed, is_archived, hidden }
struct Item     { id, project_id, section_id: Option<Id>, parent_id: Option<Id>,
                  content, description /*markdown*/, priority /*1..=4, 4 = none*/,
                  due: Option<DueDate>, deadline: Option<Date>, pinned, checked,
                  completed_at, added_at, updated_at, child_order, day_order, collapsed,
                  labels: Vec<LabelId> }
struct DueDate  { date: DateTime /*date-only or with time*/, recurrence: Option<Recurrence> }
struct Recurrence { kind /*minutely|hourly|daily|weekly|monthly|yearly*/, interval,
                    weekdays, count, end: Option<Date>, last_day_of_month, from_completion }
struct Label    { id, name, color, item_order, is_favorite }
struct Reminder { id, item_id, kind /*absolute|relative*/, due: DateTime, mm_offset, fired_at }
struct Attachment { id, item_id, file_path, file_name, file_type, file_size }
struct ObjectEvent { id, object_type, object_id, event_type, event_date, payload } // change history
```

- **Inbox** is a real project with `is_inbox = true`. It can't be deleted.
- Deletion is soft (`is_deleted`) and recoverable with undo. A real purge happens when the trash is emptied.
- Every change goes through the `Store`. The store writes to SQLite and broadcasts typed events (`ItemAdded`, `ItemUpdated`, `ItemMoved`, …). Views subscribe to these, much like Planify's Store signals, which map naturally onto GPUI's `EventEmitter` / `cx.subscribe`.
- Every mutation also produces an `ObjectEvent` row. This drives undo/redo and the task history (Planify's `ItemChangeHistory`).

### 4.2 Views

| View | Contents | Planify ref |
|---|---|---|
| **Inbox** | Tasks in the inbox project, with sections | `Filters/Inbox.vala` |
| **Today** | Overdue (collapsible) + due today, ordered by `day_order` | `Views/Today.vala` |
| **Scheduled** | Upcoming tasks grouped by day, with Overdue first. Week strip and month toggle. | `Views/Scheduled/*` |
| **Pinned** (Pinboard) | All pinned tasks | `Filters/Pinboard.vala` |
| **Labels** | List of labels, then the tasks for one label | `Views/Label/*` |
| **Completed** | Completed tasks grouped by completion date, with "uncomplete" and "delete" actions | `Dialogs/CompletedTasks.vala` |
| **Project** | Sections + tasks. **List** or **Board** (kanban columns = sections) view. | `Views/Project/{List,Board}.vala` |
| **Filter** | Priority / Tomorrow / Anytime / Repeating / Unlabelled / All | `Filters/*` |

Every list view supports:
- Sort by manual order, due date, priority, name or date added (ascending or descending), and an optional show-completed toggle.
- Drag & drop: reorder, move between sections, drop onto a project in the Navigator, drop onto a day in Scheduled.
- Multi-select (`shift`/`ctrl` click, `shift-up/down`) with bulk complete, move, label, prioritise or delete.
- Inline editing: `enter` edits the title in place, `space` opens the Task Detail panel.

### 4.3 Task capabilities (minimum bar)
- [ ] Create, edit, complete, uncomplete and delete, with undo
- [ ] **Subtasks** with unlimited nesting, collapsible, and a progress count on the parent
- [ ] **Sections** within projects; **subprojects**
- [ ] **Due date**, optional time, and **deadline**
- [ ] **Recurrence** (daily/weekly/monthly/yearly, interval, weekdays, end by date or count, "from completion"). Completing a recurring task moves it to the next occurrence.
- [ ] **Priority** P1–P4
- [ ] **Labels** (many-to-many), coloured, with autocomplete
- [ ] **Reminders**, absolute or relative to the due date, delivered as desktop notifications. They are rescheduled at midnight, as in Planify's `TimeMonitor`.
- [ ] **Pin** a task
- [ ] **Description** in Markdown, plus **attachments** (local file references)
- [ ] **Move** between projects and sections; **duplicate**; **copy as text**
- [ ] **Quick Add natural language**: `Pay rent tomorrow 9am every month p1 #home @bills`
  - date/time tokens: `today`, `tomorrow`, `next mon`, `in 3 days`, `nov 20`, `9am`, `18:30`
  - `every …` → recurrence; `p1`–`p4` → priority; `#project` / `#project/section`; `@label`; `!` → pin
  - recognised tokens are highlighted in the input before it's submitted
- [ ] **Search** across title, description and labels
- [ ] **Productivity summary** (completed per day/week). This one is a stretch goal.

### 4.4 Data and privacy
- DB path: `$XDG_DATA_HOME/metis/metis.db` (and the platform equivalents on macOS and Windows).
- **Backup/restore**: export everything to a single JSON file (Planify's `BackupManager`). Import from a Planify backup JSON is a stretch goal.
- No network access at all in v1. Encryption at rest (SQLCipher) is an option to look at in M5.

---

## 5. Architecture

```
                    ┌────────────── metis (bin) ──────────────┐
                    │ App init · keymap · menus · settings     │
                    └───────────────┬─────────────────────────┘
                                    │
          ┌─────────────────────────▼──────────────────────────┐
          │ workspace: Workspace(Entity)                        │
          │  ├ TitleBar   ├ Dock{left,right,bottom}<Panel>      │
          │  ├ center Pane<View>  ├ StatusBar<StatusItemView>   │
          │  └ ModalLayer (palette, quick find, quick add)      │
          └───────┬─────────────────────────┬──────────────────┘
                  │ subscribe(StoreEvent)   │ actions
          ┌───────▼────────┐        ┌───────▼────────┐
          │ views / panels │ ─────▶ │ store (Entity)  │──▶ SQLite (background thread)
          └────────────────┘ calls  │ in-memory index │──▶ ObjectEvent log (undo)
                                    └────────────────┘
```

- `Store` is a GPUI `Entity` that holds the in-memory model (hash maps keyed by id, plus ordered child lists). It's the single source of truth for the UI. Writes are applied to memory first and then saved to SQLite asynchronously.
- Views are cheap to rebuild. They derive filtered and sorted lists from the store whenever a `StoreEvent` arrives.
- Long lists render with GPUI's `uniform_list` (as in Zed's project panel), so even 10k tasks stay smooth.

---

## 6. Milestones

| # | Scope | Done when |
|---|---|---|
| **M0** | Workspace setup, gpui window, theme loading, `metis_ui` basics (Button, Label, Icon, ListItem) | An empty themed window opens on Linux |
| **M1: Shell** | Title bar, left/right docks with resize, status bar with items, modal layer, command palette, keymap | Zed-like empty shell; docks toggle; palette runs actions |
| **M2: Core data** | Store + SQLite + migrations, Inbox project, Navigator tree, Inbox/Project list view, create/edit/complete/delete, undo | Tasks can be managed, and they survive a restart |
| **M3: Planning** | Due dates, recurrence, priority, labels, Today/Scheduled/Pinned/Labels/Completed views, sections, subtasks, Task Detail panel | Planify's core views are at parity |
| **M4: Speed** | Quick Add NL parser, Quick Find, drag & drop, multi-select, board view, reminders | Planify's daily-driver features are at parity |
| **M5: Polish** | Backup/restore, settings UI, light theme, productivity summary, packaging (Flatpak/AppImage, dmg, msi) | Releasable 0.1 |

---

## 7. Open questions
1. **Component library:** keep `metis_ui` home-grown (the recommendation), or adopt `gpui-component` and its `gpui-pre` fork for ready-made date pickers and rich text? Decide at M2, when the date picker is needed.
2. **macOS:** use the native menu bar plus inset traffic lights (Zed's approach) and the ☰ menu on Linux/Windows? (Recommended: yes.)
3. **Multiple "spaces":** should the title-bar switcher open separate DB files (e.g. Work and Personal), or is it just a project picker in v1?
4. **Tabs/splits in the centre pane:** worth bringing over Zed's `pane_group` in v1, or leave it for later?

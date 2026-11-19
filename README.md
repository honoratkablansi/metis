# metis
Your light private project management system

Metis is a local-first desktop task manager written in Rust with
[GPUI](https://gpui.rs), the UI framework behind Zed, and
[gpui-component](https://github.com/longbridge/gpui-component) for inputs, the
date picker, switches, buttons and charts. It follows
[Planify](https://github.com/alainm23/planify)'s layout, feature set and
preferences, drawn with [Zed](https://github.com/zed-industries/zed)-style
chrome: a flat side panel, a dense header and a status bar.

Everything is stored in one SQLite file on your machine. Metis has no account,
does no sync and makes no network calls.

## Run

On NixOS (or any machine with Nix):

```sh
nix-shell --run 'cargo run --release'
```

Elsewhere you need a Rust toolchain plus the GPUI system libraries: Vulkan,
Wayland and/or X11 (xcb, xkbcommon), fontconfig and freetype. `shell.nix`
lists them.

| What | Where |
|---|---|
| Database | `$XDG_DATA_HOME/metis/metis.db` (override with `METIS_DATA_DIR`) |
| Settings | `$XDG_CONFIG_HOME/metis/settings.json` (override with `METIS_CONFIG_DIR`) |
| Backups | `$XDG_DATA_HOME/metis/backups/` |

```sh
nix-shell --run 'cargo test'
```

### Command line

```sh
metis import-planify --dry-run "Planify backup ….json"   # preview
metis import-planify "Planify backup ….json"             # import; asks if tasks already exist
metis import-planify --skip-existing "…json"            # or --replace, for scripts
metis restore <Metis or Planify backup>                 # replace all data (asks; backs up first)
metis backup
```

## Importing from Planify

Metis reads Planify's backup files (`Planify backup <date>.json`) and its
database. Use whichever is easiest:

1. **Preferences → Backups → Import from Planify.** Planify's own backups are
   listed automatically, newest first. Click **Import** on one.
2. **Choose File…** on the same page, for a backup kept somewhere else (for
   example in your notes).
3. **Drop the file** onto the Metis window.
4. **Command line:** `metis import-planify --dry-run "<file>"` to preview,
   then without `--dry-run` to import.

What comes across: projects (emoji, colour, Board/List, subprojects),
sections, tasks with priority, dates and times, completion, pin and
subtasks, plus labels (merged by name) and reminders. Planify's Inbox goes
into your Inbox. The Planify file is only read.

**Tasks that are already in Metis** (for example, when you import a newer
backup of the same Planify data) are recognised. Metis asks before touching
them: **Replace Existing** updates them to match the backup, **Skip Existing**
keeps them and imports only the new tasks, or **Cancel**. Matching projects and
sections are reused, not duplicated.

**Restore vs import:** *Restore* (Preferences → Backups → Restore from File…,
or `metis restore`) also accepts a Planify backup, but it **replaces all your
Metis data** with the backup's contents. It asks first, and offers *Import
Instead* to keep your data and add the backup.

Metis writes a backup just before every import and restore, so to undo one,
restore that backup (Preferences → Backups, or `metis restore`).

## Layout

```
┌ search · Metis · ☰ ─┬ ◧ ········ ▦ sort ⋮  ─ □ ✕ ┐
│ [Inbox 1] [Today 3] │ 🔁 Project title              │
│ [Sched 4] [Labels 9]│ description                   │
│ On This Computer  + │ ○ task  📅 Today  🏷 work      │  list view
│   🚀 Meet Metis  10 │ ▾ Section                     │
│   🔁 Weekly      11 │ + Add tasks             ( + ) │
├─────────────────────┴───────────────────────────────┤
│ ◧ ★ 2 today ⏰ 1 overdue  ◎ 2/5 done  Local · metis.db  F1 ⚙ │
└─────────────────────────────────────────────────────┘

Board view (B):                      Click a card → details sheet:
│▌Section A 2  ⋮ │▌Section B 4  ⋮ │   ┌ 📌 ⋮ ⇥ ───────────────┐
│ ☐ Full title …  │ ☐ Title         │   │ Title    [ … ]        │
│   one-line desc │   one-line desc │   │ Properties  Status · Section
│ [Today, 14:00]  │ [Nov 22] [🏷X]+1│   │   Date · Priority · Labels
│ + Add tasks     │ + Add tasks     │   │   Reminders · Deadline │
                                        │ Description · Sub-tasks │
                                        │ Attachments            │
                                        └────────────────────────┘
```

## Features

- **Views:** Inbox, Today (with Overdue), Scheduled (week strip plus tasks
  grouped by day), Labels, Pinboard, Completed, Tomorrow, Anytime, Unlabeled
  and All Tasks. You choose which ones appear in the sidebar and in what order.
- **Projects** with sections (collapsible) and subprojects. **Tasks** with
  subtasks, a description, priority P1–P4, a due date, labels and pinning.
- **Inline task card** (Planify's expanding editor), or a **Task Details**
  sidebar if you prefer. A calendar date picker, due times and reminders.
- **Board view** (`B`): kanban columns per section, with drag and drop. Click a
  card to open the **details panel** (title, properties, description,
  sub-tasks, attachments), laid out like Planify's.
- **Deadlines** and **file attachments** on tasks.
- **Drag & drop:** reorder tasks; drop them on sections, projects, Today/Inbox/
  Pinboard, or a day in Scheduled.
- **Multi-select** (`Ctrl`/`Shift`-click) with bulk complete, date, priority,
  labels, move and delete.
- **Reminders:** explicit or automatic, as desktop notifications.
- **Quick Add** (`A` or the `+` button) is Planify's add dialog: name,
  description, a toolbar for date, labels, priority, reminder, deadline and pin,
  and a Project → Section picker. It also understands natural language:
  `Pay rent friday 9am p2 #Home @bills`.
- **Summary & Productivity:** daily and weekly goals, a streak, a completion
  chart and a per-project breakdown.
- **Restore** any backup, and **import from Planify** (see below).
- **Quick Find** (`Ctrl+F` / `Ctrl+K`) searches views, projects, labels and
  tasks.
- Complete a task with an optional **Undo** toast. **JSON backups** can be
  automatic (daily) or manual.
- **macOS:** native menu bar with inset traffic lights. Linux/Windows draw
  Planify-style window buttons.
- Planify's **keyboard shortcuts** (`F1` lists them).

## Preferences

The Preferences dialog (`Ctrl+,`) has the same pages and options as Planify's.

| Page | Options | Status |
|---|---|---|
| Home View | any filter or project | works |
| General | project sort and order, clock format, start of week, smart date recognition | works |
| General | Run on Startup (writes an XDG autostart entry) | implemented, not yet tested on a real session |
| General | Run in Background | saved only (needs a tray icon) |
| Task Settings | completion with undo, default priority, cross out completed, new task position, always show completed subtasks, open in sidebar, single task focus, always show details sidebar | works |
| Task Settings | Reminders: enabled + "Automatic reminders" lead time | works |
| Task Settings | complete tone, markdown, spell checking | saved only |
| Sidebar | task count, width (or drag the divider), list view for filters, show status bar, views and their order | works |
| Appearance | follow system, Light / Dark / Dark Blue, accent colour, font size | works |
| Appearance | use system accent | saved only |
| Calendar Events, Accounts | | placeholders (Metis is local-only for now) |
| Quick Add | save last project, keep adding, keep task properties | works |
| Backups | automatic daily backup, number to keep, location, back up now, restore (list or file), import from Planify | works |

## Third-party assets and code

- Icons: [Lucide](https://lucide.dev) (ISC), see `assets/icons/LICENSE`
- UI font: IBM Plex Sans (SIL OFL 1.1), see `assets/fonts/LICENSE-IBM-Plex.txt`
- UI widgets: gpui-component 0.5.1 (Apache-2.0)
- `vendor/xattr` is `xattr 0.2.3` (MIT/Apache-2.0) with a one-line patch so
  `gpui 0.2.2` builds against current `libc`

# metis
Your light private project management system

Metis is a local-first desktop task manager written in Rust with
[GPUI](https://gpui.rs), the UI framework behind Zed. It follows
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

## Layout

```
┌ search · Metis · ☰ ─┬ ◧ ············· sort ⋮  ─ □ ✕ ┐
│ [Inbox ] [Today   ] │ 🚀 Project title               │ Task Details
│ [Sched.] [Labels  ] │ description                    │ (optional)
│ On This Computer  + │ ○ task   · date · labels       │
│   🚀 Meet Metis  10 │ ▾ Section                      │
│                     │ + Add tasks              ( + ) │
├─────────────────────┴────────────────────────────────┤
│ ◧ ★ 2 today  ⏰ 1 overdue   Local · metis.db  Dark  F1 ⚙│
└──────────────────────────────────────────────────────┘
```

## Features

- **Views:** Inbox, Today (with Overdue), Scheduled (week strip plus tasks
  grouped by day), Labels, Pinboard, Completed, Tomorrow, Anytime, Unlabeled
  and All Tasks. You choose which ones appear in the sidebar and in what order.
- **Projects** with sections (collapsible) and subprojects. **Tasks** with
  subtasks, a description, priority P1–P4, a due date, labels and pinning.
- **Inline task card** (Planify's expanding editor), or a **Task Details**
  sidebar if you prefer.
- **Quick Add** (`A` or the `+` button) understands natural language:
  `Pay rent friday p2 #Home @bills`.
- **Quick Find** (`Ctrl+F` / `Ctrl+K`) searches views, projects, labels and
  tasks.
- Complete a task with an optional **Undo** toast. **JSON backups** can be
  automatic (daily) or manual.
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
| Task Settings | complete tone, markdown, spell checking, automatic reminders | saved only |
| Sidebar | task count, width (or drag the divider), list view for filters, show status bar, views and their order | works |
| Appearance | follow system, Light / Dark / Dark Blue, accent colour, font size | works |
| Appearance | use system accent | saved only |
| Calendar Events, Accounts | | placeholders (Metis is local-only for now) |
| Quick Add | save last project, keep adding, keep task properties | works |
| Backups | automatic daily backup, number to keep, location, back up now | works |

## Third-party assets and code

- Icons: [Lucide](https://lucide.dev) (ISC), see `assets/icons/LICENSE`
- UI font: IBM Plex Sans (SIL OFL 1.1), see `assets/fonts/LICENSE-IBM-Plex.txt`
- `src/text_input.rs` is adapted from GPUI's `examples/input.rs` (Apache-2.0)
- `vendor/xattr` is `xattr 0.2.3` (MIT/Apache-2.0) with a one-line patch so
  `gpui 0.2.2` builds against current `libc`

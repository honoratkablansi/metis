# Habits: Design

> A weekly habit tracker. A habit is something you want to do N days a week
> ("Run, 3× a week"). You tick the days you did it, and Metis shows how the
> week is going and how many weeks in a row you met the target.

Status: **built** (2026-11-21, branch `feat/habits`): H1–H5, H7 and H8 are in
the app; H6 (zero-knowledge streak proofs) was a spike that ended GO and is
not in the app yet (§9.2). Decisions of 2026-11-21 are folded in (§11). Local
by default: habits touch the network only through the opt-in Midnight
features of §9 (sealing weeks, partners, stakes). Facts about Midnight and Compact marked ⏳ must be checked
by compiling and running code before the phase that needs them, as in
NOTARIZE.md.

---

## 1. What it does

1. You create a habit with a name, an emoji, a colour, a **weekly target**
   (1–7 days) and, optionally, a **project**.
2. The **Habits** view shows the current week as a grid: one row per habit,
   one cell per day. Clicking a cell ticks or unticks that day.
3. Each row shows the week's progress (`2/3`) and the **streak**: how many
   weeks in a row the target was met.
4. You can step back to earlier weeks to fill in days you forgot, and archive
   habits you no longer follow without losing their history.

**Goals:** fast to tick (one click, no dialog), honest numbers, history kept,
no change to how tasks work.

**Non-goals (v1):** recurring tasks (designed separately; see §2), habits
on fixed weekdays, counts per day ("8 glasses"), reminders. Habits are not
part of task or project notarizations; they have their own seals (§9.1).

---

## 2. Why habits aren't recurring tasks

| | Task | Habit |
|---|---|---|
| Done | once, then it goes to Completed | never; you tick days |
| Date | due date, deadline | none; the week is the unit |
| Success | checked | target met this week |

Recurrence ("repeat every Monday") is still ⏳ in DESIGN.md §4.3. Modelling
habits as repeating tasks would make the habit tracker wait for it, then mix
two sets of rules in one table. Every task count (Today, Completed, the daily
goal, the streak, the chart, Notarize snapshots) would have to filter habit
ticks out. Separate tables keep both sides simple.

---

## 3. Rules

### 3.1 The target is days per week

A habit's target is **N days in the week (1–7), any days**. "Run 3× a week" is
met by Mon/Tue/Wed as much as by Mon/Thu/Sat. Habits on fixed weekdays are not
in v1 (§9).

### 3.2 The week

Weeks start on the **Start of the Week** setting (Preferences → General),
the same as the Scheduled strip and the Productivity panel. Changing the
setting regroups the history. No data changes, only the counting.

### 3.3 Ticking

- One tick per habit per day. Clicking a ticked day unticks it.
- Past days can be ticked (catching up). **Future days cannot.**
- Days before the habit was created can be ticked too, so a habit you already
  followed can start with history. Its streak counts them.

### 3.4 Progress and streak

- **This week:** `ticks / target`, capped visually at the target (`4/3`
  shows as met, with the real count in the tooltip).
- **Streak (weeks):** the number of consecutive weeks with
  `ticks ≥ target`, ending with the current week if it's already met,
  otherwise with last week. The same rule as the daily streak
  (`Store::streak`). A week that isn't over yet never breaks the streak.
- **Best streak** is computed from the full history, never stored.
- Changing the target applies to every week, past ones included. Simple and
  predictable. Keeping a target per week would mean a history table for one
  number (revisit only if asked).

### 3.5 Projects

- A habit belongs to **at most one project**. No project = a global habit.
- **Deleting a project keeps its habits** and makes them global
  (`ON DELETE SET NULL`). Losing months of ticks because a project was
  cleaned up would be worse than an orphaned habit.
- Habits of an **archived** project are hidden with it and come back when
  it's unarchived.
- Moving a habit to another project keeps its history.

---

## 4. Data (SQLite, `src/store.rs`)

```sql
CREATE TABLE IF NOT EXISTS habits (
  id            INTEGER PRIMARY KEY,
  project_id    INTEGER REFERENCES projects(id) ON DELETE SET NULL,
  name          TEXT NOT NULL,
  emoji         TEXT NOT NULL DEFAULT '',
  color         TEXT NOT NULL DEFAULT '',
  weekly_target INTEGER NOT NULL DEFAULT 7 CHECK (weekly_target BETWEEN 1 AND 7),
  child_order   INTEGER NOT NULL DEFAULT 0,
  is_archived   INTEGER NOT NULL DEFAULT 0,
  added_at      TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS habit_checks (
  habit_id INTEGER NOT NULL REFERENCES habits(id) ON DELETE CASCADE,
  day      TEXT NOT NULL,              -- YYYY-MM-DD, local date
  PRIMARY KEY (habit_id, day)
);
```

```rust
struct Habit { id, project_id: Option<Id>, name, emoji, color,
               weekly_target: u8, child_order, is_archived, added_at }
```

- Like the rest of the store, habits and their checks are cached in memory
  (`HashMap<Id, BTreeSet<NaiveDate>>` for checks) and every write goes
  straight to SQLite.
- `CREATE TABLE IF NOT EXISTS` on open is the whole migration. Older
  databases simply gain the tables.
- Store API: `add_habit`, `update_habit`, `move_habit` (order / project),
  `archive_habit`, `delete_habit`, `toggle_habit_day(id, day)`,
  `habit_week(id, week_start) -> [bool; 7]`, `habit_streak(id, today, sow)`,
  `habit_best_streak(id, sow)`.

### 4.1 Backup and restore

- Backup **version 5** (Teams took version 4) adds `habits`, `habit_checks`
  and `habit_seals` (each seal's leaves with their salts, §9.1).
- Restoring version ≤ 4 keeps the current habits, made global (project ids
  change), and leaves their ticks alone.
- A habit without a name makes the restore fail, with nothing changed. A habit
  pointing to a missing project is made global, and a check pointing to a
  missing habit (or with a bad date) is skipped; both are counted in the log.
- Planify has no habits, so the importer is unchanged.

---

## 5. UI

### 5.1 Sidebar

A **Habits** filter card next to the others (`View::Filter("habits")`), with
the count of habits still short of their target this week. It can be hidden
like the other cards (Preferences → Sidebar).

### 5.2 Habits view

```
 Habits                                  ‹  Nov 16 – 22  ›   Today   +
 ─────────────────────────────────────────────────────────────────────
                     Mon Tue Wed Thu Fri Sat Sun   week   streak
 Inbox / global
   🏃 Run             ●   ·   ●   ·  [·]  ░   ░    2/3     4 wk
   📖 Read 20 min     ●   ●   ●   ●  [●]  ░   ░    5/5 ✓   9 wk
 Metis
   🧪 Write a test    ·   ●   ·   ·  [·]  ░   ░    1/2     –
```

- Grouped by project (global habits first, then projects in sidebar order).
  Groups collapse like sections.
- `●` ticked, `·` not ticked, `[ ]` today, `░` future (not clickable).
- `‹ ›` change week, **Today** jumps back. The header shows the date range.
- A met week shows a check in the habit's colour. The streak cell's tooltip
  shows the best streak.
- Row ⋮ menu: Edit, Move Up / Move Down, Move to Project, Share This Week with
  the Team (team projects, §9.3), Export Proof (sealed weeks, §9.1), Archive,
  Delete (with confirmation: "deletes N ticked days").
- As built, reordering and moving go through the menu, not drag and drop.
- Archived habits: a "Show archived" toggle in the view's ⋮ menu.
- Empty state: a short line and an **Add Habit** button.

### 5.3 Add / edit dialog

Name, emoji, colour, **Days per week** (the `ui.rs` stepper, 1–7) and
**Project** (the same picker as the add-task dialog, plus "No project").
Opened from `+` in the Habits header, or from a project's ⋮ menu → Add Habit
(the project is preset).

### 5.4 Project view

A project with habits shows a slim **Habits** strip above its tasks: each
habit's emoji, `2/3` and today's cell, clickable. A link opens the Habits view.
As built, the strip shows whenever the project has active habits (no per-project
switch), and the project's ⋮ menu has **Add Habit**.

### 5.5 Summary & Productivity

A **Habits** tile next to Today, This week, Streak and Open: "2 / 5" on track
this week with a progress bar, and the top current streak. Habit ticks don't
count towards the task goals, the daily streak or the chart.

### 5.6 Keyboard

In the Habits view: arrow keys move between cells, `Space` ticks, `[` / `]`
change week, `T` goes to this week, `A` (and the floating **+**) adds a habit.

---

## 6. Command line (`src/cli.rs`)

```
metis habit list [--week YYYY-MM-DD]
metis habit add <name> [--days N] [--project <name>]
metis habit check <name|id> [--day YYYY-MM-DD]     # default: today
metis habit uncheck <name|id> [--day YYYY-MM-DD]
```

Names match case-insensitively. An ambiguous name lists the matches and
fails. Future days are refused, as in the app.

---

## 7. Source layout

```
src/habits.rs     Habits view, project strip, add/edit dialog
src/store.rs      habits / habit_checks tables, cache, API, streak maths, backup v4
src/sidebar.rs    Habits filter card
src/settings.rs   "habits" view id, title, icon; sidebar visibility
src/productivity.rs  Habits row
src/habit.rs      tables, cache, store API, week and streak maths, backup
src/habits_ui.rs  Habits view, project strip, add/edit dialog, keyboard
src/habit_cli.rs  metis habit …
src/cli.rs        verify-proof (habit proofs), notarize --habit-week (devnet)
src/habit_seal.rs Midnight: week snapshots, leaves, the seal index, proofs (§9.1)
src/habit_seal_ui.rs  Midnight: seal menu, dialog, badge, export, automatic seals
src/habit_team_ui.rs  Teams: share a week, vouch (§9.3)
midnight/contract/habit_stake.compact   Midnight: stakes (§9.4)
```

---

## 8. Phases

| Phase | Content | Done when |
|---|---|---|
| **H1** | Tables, cache, store API, week and streak maths, backup v4 | unit tests: toggle twice = no tick, future day refused, streak across Monday/Sunday week starts, current week not met doesn't break the streak, target change, project delete keeps habits, backup v4 round trip, v3 backup still restores |
| **H2** | Sidebar card, Habits view, add/edit dialog, archive, delete | headless screenshots (Midnight Mono, light and dark): empty state, a week with met and unmet habits, an earlier week, the dialog |
| **H3** | Project strip, Productivity row, keyboard, drag & drop | screenshots of a project with habits and of the Productivity panel |
| **H4** | `metis habit` commands, CHANGELOG, DESIGN.md §4 | CLI tests (ambiguous name, `--day` in the future) |
| **H5** | Weekly seals and habit proof files (§9.1), on the existing notary contract | golden vectors for `metis.habit-week.v1` and the Merkle root; a week sealed on Preview; a one-habit proof checked by `metis verify-proof` without the other habits; "changed after seal" shown after an edit |
| **H6** ✅ spike: GO | Streak-proof spike (§9.2) | a small circuit compiled with full keys and run on the devnet: deadline checked at seal time, inclusion proved without revealing the week, N weeks counted; costs written here. Go / no-go for building it |
| **H7** | Stakes (§9.4) on Preview | contract compiled and run on the devnet, then Preview: stake, refund on a met target, forfeit after the deadline, referee mode; self-settle mode only if H6 was a go (it needs §9.2's deadline check); security review passed; every ⏳ in §9.4 checked |
| **H8** | Partners (§9.3) | `habit.week` / `habit.vouch` events, Vouch and Doubt in Activity; unit test: own-week and missing-week vouches not applied |

**As built (2026-11-21), against the "done when" column:**
- **H1** ✅ Backup went to version **5** (Teams took 4); v1–v4 still restore.
- **H2** ✅ Screenshots taken in Midnight Mono **light** only (dark not taken).
- **H3** ✅ Reordering and moving use the row menu instead of drag and drop.
- **H4** ✅ Also `metis habit add`.
- **H5** ✅ An index of leaves instead of a Merkle root (§9.1); golden vector for
  the leaf. Sealed and verified on the **local devnet**, not yet on Preview.
- **H6** ✅ Spike ended **GO** (Poseidon). Run against the local proof server,
  not deployed to the devnet; not built into the app.
- **H7** ✅ Referee mode on the **local devnet** (short-week build for payouts),
  and a stake from the app; not on Preview. Self-settle not built (needs H6).
- **H8** ✅ Also checked with two Metis instances sharing a folder: Max shared a
  week, Lea vouched, Max's row showed "shared, 1 vouched".

---

## 9. Midnight (opt-in)

Everything in this section is off unless Notarize is enabled, and runs on the
same network, wallet and in-process prover (NOTARIZE.md §12). It is built
after H1–H4.

**What the chain can and can't prove.** Midnight can't know whether you ran.
Ticks are always your own word. What it can prove is **when** a record existed
(§9.1), **facts about** a record without showing it (§9.2), and, with Teams,
that **someone else** vouched for it (§9.3). Stakes (§9.4) put tokens on top of
those and inherit the same limit.

### 9.1 Weekly seals (H5)

At the end of a week, Metis notarizes one snapshot of that week's ticks. The
proof shows the record existed no later than that block, so a perfect history
can't be filled in afterwards. That is what makes a streak believable to
someone else (a coach, a therapist, a partner).

- **Snapshot** `metis.habit-week.v1`, canonical JSON like
  `metis.snapshot.v1`: week start, start-of-week setting, and per habit its
  name, emoji, target, the seven days as booleans, and met / not met.
- **One commitment per week for all habits**: each habit is a leaf
  `SHA-256(salt_h ‖ pad32("metis:habit:leaf:v1") ‖ SHA-256(snapshot_h))` with
  its own salt. As built, the leaves go in a canonical **index**
  (`metis.habit-seal.v1`: week start, start of the week, the sorted leaves,
  `taken_at`), and the index is notarized exactly like a task snapshot:
  `SHA-256(salt ‖ pad32("metis:notary:v1") ‖ SHA-256(index))`. One transaction
  a week, and one habit can be shared **without revealing the others**: they
  are salted hashes in the index. Compared with a Merkle root, the index shows
  the number of habits (a Merkle path shows its depth, about the same) and
  lets the whole existing Notarize pipeline (records, submission, resume,
  lookup, `verify-proof`) carry seals with no change.
- **The existing notary contract is used unchanged.** It accepts any 32-byte
  commitment (`midnight/contract/notary.compact`).
- **Sealing**: "Seal this week…" in the Habits view's ⋮, or an opt-in
  automatic seal when the week ends (the next time Metis runs, if it was
  closed). A sealed week shows a small seal in the header. Editing a sealed
  week is allowed but shows **"changed after seal"** on that habit, and the
  proof file still holds the sealed version.
- **Proof file** `<habit>-<week>.metis-proof.json`: a normal proof file of the
  index (`metis.proof.v1`) plus a `habit` field with that habit's snapshot and
  leaf salt. `metis verify-proof` checks the leaf is in the sealed index, then
  the commitment on-chain, and prints e.g. *"Run, week of Nov 16, 2026: 3/3
  days, target met" existed in this form no later than block 20298*. Older
  Metis versions ignore the `habit` field and verify the seal itself. One week
  per file.
- **Checked on the local devnet** (2026-11-21, `metis notarize --habit-week
  2026-11-16 --habit 1 --native --dev-config …`): sealed in block 20298 in
  23 s (6.6 s proving), the one-habit proof verified on-chain and doesn't
  contain the other habit's name, and an edited tick count is rejected. Not
  yet tried on Preview.
- **Cost**: one DUST fee per sealed week.
- **Public**: a random-looking value per week, its time, the paying wallet.
  A seal every Sunday from one wallet shows that it tracks *something* weekly.
  The fresh-wallet option of NOTARIZE.md §8 applies.

### 9.2 Streak proofs in zero knowledge (H6, spike first)

Claim: "this habit met its target for N consecutive weeks, and each week was
sealed before it ended (plus a grace period)", without revealing the habit's
name, its days, or which weeks.

Sketch (every point ⏳):
- A **second contract** whose seal circuit checks the deadline when the seal
  is recorded. A circuit can only compare against block time
  (`blockTimeLt`/`blockTimeGte`, NOTARIZE.md §3), not read it, so "sealed in
  time" has to be checked then, not later.
- Sealed leaves go in a structure a later proof can show inclusion in without
  naming the leaf, probably a `MerkleTree` instead of the notary's `Set`.
- A proof circuit opens N week leaves, checks they are consecutive and the
  same habit (a per-habit secret inside the leaf), and counts the met weeks.
  N has a fixed maximum because Compact unrolls loops.
- The output is a proof file a verifier checks against the contract, or a
  public "streak attestation" recorded on-chain.

**Spike result (2026-11-21): GO, with Poseidon leaves** (`midnight/habit/`,
details and exact commands in `midnight/habit/SPIKE.md`):
- **Leaf v2** = hash(domain, per-habit secret key, the week's first day as
  days since 1970-01-01, ticks, target). Days, not seconds: week starts are
  604800 ± 3600 s apart across daylight-saving changes.
- **`seal(day)`** accepts a seal from the week's start until 7 days + 2 days
  of grace (block time), computes the leaf in the circuit and inserts it into
  one shared `HistoricMerkleTree<20, Bytes<32>>`. A leaf in the tree is itself
  proof its week was sealed in time.
- **`streak4` / `streak8`** prove N consecutive met weeks (week i is first
  day + 7i, one key for all, every path to a root the contract knows),
  disclosing the count, a minimum target, a "not before" day, the verifier's
  nonce and a tag that is stable per habit and nonce. Not disclosed: the
  habit, its key, which weeks, days or ticks.
- Compiled with full keys, 34 execution tests (gap week, other habit, unmet
  week, borrowed path, late seal, unknown root all refused), proved on the
  local proof server with tampered inputs refused.

| Circuit (Poseidon) | k | Prover key | Proving time |
|---|---|---|---|
| seal | 9 | 0.45 MB | 0.5–0.6 s |
| streak4 | 12 | 3.6 MB | 2.1–2.5 s |
| streak8 | 13 | 7.1 MB | 3.9–5.0 s |

The SHA-256 version works too but is marginal (streak8: 90 MB key, ~30 s).
**v1 seals (§9.1) can't carry over**: opening JSON with SHA-256 in a circuit
isn't realistic, and the notary's `Set` reveals its element. A v2 seal would
be sent next to the v1 one. Not verified: fees and acceptance on a node
(nothing deployed), Poseidon stability across compiler versions, verifying a
proof outside a transaction. Open before building: one seal per habit or
batched, streaks longer than 8 weeks, proof as a transaction or a file, and
backing up each habit's secret key (lose it and past seals can't be proved).

### 9.3 Partners (H8)

A habit in a team project can **share a week** with the team: a signed
`habit.week` event (the habit's share id, name, week start, ticks and target;
the days stay on this computer), sealed with the team key like other team
events (TEAMS.md §5). Teammates see it in **Activity** with **Vouch** and
**Doubt** buttons, which post `habit.vouch` (the shared event's id, met or
not). A vouch is applied only for a shared week that exists and isn't the
voucher's own. The habit row shows "shared, 2 vouched". This is the only
option that adds evidence beyond the user's own word, and it needs no new
chain logic. Older Metis versions show these events as "posted".

### 9.4 Stakes (H7)

Put tokens on a habit: stake an amount for a number of weeks, get it back if
the target is met, lose it to a chosen destination if not.

**Rules**
- A stake covers **one habit, a fixed run of weeks** (1–52) and an amount of
  NIGHT. It is created from the habit's ⋮ → **Stake on this habit…**, which
  says plainly what can be lost and who decides.
- **Settlement mode**, fixed when staking (can't be changed later):
  - **Referee** (recommended): a partner's key (a Teams member, §9.3, or any
    Midnight key) decides met / not met each week. The user can't settle
    their own stake.
  - **Self-settle with seals**: the stake is refunded week by week when the
    week was sealed on time (§9.1, or §9.2 once it exists) and marked met.
    Honest only as far as the user is. The dialog says so.
- **Forfeit destination**, fixed when staking: a charity / cause address, the
  referee, or burned (sent where nobody can spend it ⏳).
- **Deadlines**: each week has a grace period (default 2 days) for sealing or
  refereeing. A week left unsettled after the grace period counts as **missed**
  in self-settle mode, and as **met** in referee mode, so an absent referee
  can't take the stake.
- **No early withdrawal.** Ending a stake early forfeits the rest. That's the
  point of a stake; the dialog asks for confirmation.
- **Testnet only** until mainnet is designed (MAINNET.md). On Preview,
  tNIGHT has no value, so stakes are symbolic there. Real stakes on mainnet
  need a legal review first (a wager in some places) and are not planned.

**Contract `habit_stake`** (sketch, every point ⏳)
- Ledger: stakes keyed by id, each with the staker's key commitment, the
  referee's key commitment (or none), the forfeit destination, the amount per
  week, the start week, the number of weeks, and the weeks settled.
- `stake(...)`: receives the NIGHT into the contract (unshielded,
  `receiveUnshielded` ⏳) and records the stake.
- `settle(id, week, met)`: referee mode, callable by the referee only (proved
  knowledge of the referee's secret, not `ownPublicKey()`, see
  compact-security). Sends that week's amount back to the staker or to the
  destination (`sendUnshielded` ⏳).
- `claim(id, week, seal)`: self-settle mode. Checks the week's seal is in the
  seal contract and was made in time (via §9.2's deadline check), then refunds.
- `expire(id, week)`: anyone can call it after the grace period; applies the
  default of the mode (above). Needs a block-time comparison ⏳.
- The habit's name and days never go on-chain. Public: the amounts, the
  schedule, the wallets, and which weeks were met or missed.

**As built (H7)** — contract in `midnight/stake/` (details, verified token
API, tests, security review and devnet run in `midnight/stake/FINDINGS.md`),
Rust in `src/stake/` and `src/native/stake.rs`, UI in `src/habit_stake_ui.rs`:
- Changes from the sketch above: weeks are counted from a per-stake start
  time (the contract can't know the user's week); **burn became lock** (there
  is no way to burn unshielded tokens; locked NIGHT stays in a contract whose
  maintenance authority is final, so nothing can move it); forfeits go only
  to a user address; grace is set per stake (default 2 days); referee mode
  only (self-settle waits for H6).
- Metis refuses to stake into a contract unless its maintenance authority is
  final and its verifier keys are the ones compiled into Metis.
- **In the app**: a habit's ⋮ → **Stake on This Habit…** (amount per week,
  1–52 weeks, the referee's id, missed weeks to an address or locked); the row
  then reads "staked 20 tNIGHT · 4 of 4 weeks to go". Habits ⋮ → **Stakes…**:
  the stake contract (Use / Deploy on the local devnet), your stakes with each
  week's state (ahead, to settle, met, missed, back, or claim once the grace
  period is over), and **You referee**: your referee id and Met / Missed for
  each week in its settle window. The referee secret and the stake records are
  in backups. Mainnet is refused.
- **Checked on the local devnet**: with a short-week build of the same source
  (`build.sh --dev`, 180 s weeks), stake 15 tNIGHT, settle met (+5 to the
  staker), settle missed (+5 to the forfeit address), expire after grace (+5
  to the staker), contract back to 0, double settle refused. From the app, a
  20 tNIGHT stake into the production contract landed and showed in the row
  and in Stakes.
- **Not verified**: settle and expire with the production (7-day) build on a
  node, and from the app (the weeks haven't ended); any public network;
  that staked NIGHT stops generating DUST. Referees settle in **Stakes…**, not
  yet from the Teams feed; prover keys are read from the local build
  (`midnight/stake/managed/…/keys`), so stakes need a developer build until
  the keys are published and downloaded like the team contract's.

**Privacy and trust: what users should know**
- In self-settle mode a stake is a promise to yourself with a penalty, not
  proof to anyone else.
- Stake amounts, dates and outcomes are public and linked to the wallet,
  unlike seals (§9.1), which hide everything but the time.
- Tokens sent to the contract can only leave through its circuits. A bug in the
  contract could lock them. H7 had a security review (own pass plus an
  independent reviewer: no Critical, High or Medium issue in the contract;
  `midnight/stake/FINDINGS.md` §5) before anything goes to Preview.

---

## 10. Later

- **Fixed weekdays** ("Mon, Wed, Fri"): a `days` bitmask next to
  `weekly_target`. A week is met when every chosen day is ticked.
- **Counts per day** ("8 glasses"): a `count` column on `habit_checks` and a
  daily goal per habit.
- **Reminders**: reuse the 20-second reminder loop, at a time per habit, only
  on days not ticked yet while the week is still short.
- **History**: a year heatmap per habit in its details.

---

## 11. Decisions (2026-11-21)

- Habits are separate from tasks and from recurrence (§2).
- The target is N days per week, any days (§3.1). Fixed weekdays later (§9).
- Habits have their own view, not a section of Today (§5.2).
- A habit can belong to a project; deleting the project keeps the habit
  as a global one (§3.5).
- Midnight features are opt-in and come after H1–H4: weekly seals on the
  existing notary contract first (H5), a streak-proof spike (H6), stakes on
  testnet (H7), partners after Teams (H8) (§9).
- Stakes are offered, with a referee as the recommended settlement mode, and
  testnet only (§9.4).

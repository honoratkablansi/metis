# Teams: Design

> Opt-in. One or more project leads share a project with a team. Members commit
> to tasks, post comments, status updates and encrypted attachments, and leads
> follow everything in an activity feed. The team's rules are fixed when the
> team is created and can change only when every lead agrees, on-chain.

Status: **in progress** (branch `teams`, 2026-11-21). Built and tested: T0
(identities, pre-rotation, signed and encrypted events, acceptance rules,
backup v4), T1 (the team contract and its Rust client; devnet runs pass),
T2 (shared folder, sync, the app's Teams UI, `metis team …`), T3 (relay,
encrypted attachments, pruning), T4 (governance in the app, on-chain
member list, batch anchoring with receipts, the team wallet paying
members' calls — proven on the devnet), T5 (anonymous mode: contract,
client and app; devnet run passes). A security review was done and
its findings fixed (§14). §14 lists where the build departs from this
design. Facts about Midnight and Compact marked ⏳ must be
checked by compiling and running code before the phase that needs them (see
NOTARIZE.md for why).

---

## 1. What it does

1. A lead creates a **team project** and sets its **team policy** (§3): the
   leads, the membership mode, the transport, what is anchored on-chain, and
   the retention rule. Metis deploys the team's **contract** on Midnight and
   records the policy there.
2. Leads invite people. An invite is a small file or link. The invitee's Metis
   creates (or reuses) their identity, joins, and receives the project.
3. A member **commits** to a task ("I'll do this"), then posts **updates**:
   comments, status (in progress, blocked, done), progress notes, **encrypted
   attachments**, and optionally a notarization of the result.
4. Leads see every update in an **Activity** feed (per project and for all
   teams), and as a thread in each task's details. Members see the same feed
   for the tasks and the policy changes they can read.
5. Every update is **signed by its author (or proven, in anonymous mode) and
   checked against the team's membership before it is shown**. Anything that
   fails is set aside and counted, never shown as real.
6. **Anyone can replace a compromised identity key** (§2.2), and the team keeps
   accepting them while the attacker's key stops working.
7. **Changing the policy, adding or removing a lead, or pruning old events
   needs every lead's approval, recorded on-chain.** Every member can see the
   proposal, the approvals and the result (§3).

**Goals:** private by default (contents end-to-end encrypted everywhere; the
chain holds only hashes and ids), no central account, verifiable authorship,
recoverable identities, transparent team rules.

**Non-goals (v1):** real-time co-editing, members editing task definitions,
chat, mobile, mainnet.

---

## 2. Identities and keys

### 2.1 Keys

Each person has one **identity**, shared by all their teams.

| Key | What for | Where it lives |
|---|---|---|
| **Identity root** (32 bytes) | derives everything below; shown once as a 24-word **recovery phrase** | **not kept on the device** after setup; the person writes the phrase down |
| **Signing key** *n* (Ed25519, *n* = 0, 1, 2…) | signs events | OS keyring (`dev.metis.Metis` / `team-signing-key`) |
| **Next-key commitment** | SHA-256 of signing key *n*+1's public key | published in the identity record and on-chain (§2.2) |
| **Exchange key** *n* (X25519, from signing key *n*) | receives team keys | derived |
| **Chain secret** *n* | proves membership or lead status to the team contract | keyring, derived from the root per generation |
| **Team key** per epoch (XChaCha20-Poly1305) | encrypts event bodies and attachments | SQLite `team_keys` |

- Without a keyring Teams refuses to start, the same as Notarize.
- Crates: `ed25519-dalek`, `x25519-dalek`, `chacha20poly1305`, `uuid` (new);
  `sha2`, `keyring`, `bip39` (already used).

### 2.2 Replacing a compromised key (pre-rotation)

Signing with the old key can't authorize a replacement, because an attacker
who stole the key could replace it first. So every identity **commits in
advance to its next key**:

- Generation *n* publishes `next = SHA-256(pubkey of signing key n+1)`.
  Key *n*+1 is derived from the identity root, which isn't on the device. A
  thief who copies the keyring has key *n* but can't produce key *n*+1.
- **Rotate Key** (Preferences → Accounts → Teams) asks for the recovery
  phrase, derives key *n*+1, and writes a `key.rotate` event that:
  - reveals pubkey *n*+1 (it must hash to `next`) and commits to key *n*+2;
  - names `last_good_seq`, the last event the person really wrote with key
    *n*;
  - is signed by key *n*+1.
- Everyone then **rejects events from key *n* after `last_good_seq`**, and
  any event that conflicts with one up to it (a fork). The team key moves to a
  new epoch, so the thief can't read new events either.
- **On-chain** (all modes, §3): the identity's chain record works the same
  way. The contract stores `(current id, next commitment)`, and `rotate`
  accepts only a secret matching `next`. A thief holding chain secret *n*
  can't rotate and is locked out as soon as the owner does.
- **Works for leads too.** A lead's rotation is a single on-chain call, not a
  policy change, so it doesn't need the other leads.
- **Losing the phrase** means you can't rotate. If your key is also stolen,
  the leads must remove that identity and invite you as a new one.
  Rotating proactively (for example on a new laptop) is encouraged.

---

## 3. Leads, policy and governance (on-chain, every team)

Every team has a **team contract** on Midnight, deployed by the creating lead's
Metis (as `metis notarize --deploy` deploys the notary). It holds the lead set
and a **hash of the policy**. The policy itself travels encrypted to team
members, who check it against the hash on-chain. So members can read the
rules and the public sees only that the rules exist and when they changed.

Like the notary, the contract ends **immutable**: its maintenance authority
is empty (no committee, one signature needed), so nobody can ever change its
circuits; only the leads change its state, through those circuits. Its 15
circuits' verifier keys (about 2 KB each) don't fit in one block, so Metis
deploys it in stages, each paid by the deploying wallet and waiting for its
block: the deploy with as many circuits as fit in half a block, maintained
meanwhile by a one-off key derived from the deploying wallet and the team;
then maintenance updates adding the other verifier keys, the last one also
replacing the authority by the empty one. Metis uses a team contract only if
its authority is empty and its circuits are exactly the compiled ones; an
interrupted deploy is detected that way and resumed by the same wallet.

### 3.1 The policy (set at creation)

```json
{"v":1, "team":"<uuid>", "name":"…",
 "leads":["<identity id>", "…"],
 "membership":"roster | chain | anonymous",
 "transport":{"carrier":"folder | relay", "folder":"…", "relay":"https://…"},
 "anchor":{"governance":"always", "task.commit":true, "task.status":true,
           "comment":false, "attachment":false, "notarized":true},
 "retention":{"prune_allowed":true, "min_age_days":365},
 "attachments":{"max_mb":25},
 "inactive_lead":{"inactive_days":90, "notice_days":30},
 "fee_payer":{"who":"<lead identity id> | relay", "fee_quota":50, "monthly_cap_dust":"…"},
 "anchor_batch":{"minutes":10, "max_ids":256},
 "anon":{"daily_posts":20}}
```

- The **New Team Project** dialog asks for every field, with defaults and
  the cost and visibility of each choice spelled out.
- The policy is stored as exact bytes; its SHA-256 is what the contract
  holds, so it is never re-serialized to check.

### 3.2 Changing anything: every lead must agree

Changes covered: any policy field, adding or removing a lead, switching
membership mode or carrier, and pruning (§7).

1. A lead writes a **proposal** event (the new policy, or the prune
   request) and calls `propose(hash)` on the contract.
2. Each other lead reviews it in Metis (it shows the difference from the
   current policy) and calls `approve(hash)`, or writes a `reject` event.
3. When every current lead has approved, `adopt(hash)` makes it the active
   policy on-chain. Until then the old policy stays in force.
4. Members see each step in the feed (**Proposed**, **Approved by 2 of 3**,
   **Adopted**, or **Rejected**), and Metis checks the result against the
   chain.

- **Removing a lead** needs every *other* lead's approval, so a lead can't
  block their own removal.
- **Inactive lead.** If a lead has made no on-chain call (approve, reject,
  propose, rotate, or a **Still Here** check-in) for `inactive_days`, the
  other leads can all approve a `remove_inactive` proposal. It is **not
  adopted at once**: a notice period of `notice_days` starts, shown in every
  member's feed and sent as a notification to that lead. Any on-chain call by
  that lead during the notice cancels it. Otherwise any lead can adopt it
  once the period is over. This keeps a lost key and phrase from freezing the
  team forever, without letting leads quietly push out an active one. Both
  durations are policy fields (defaults 90 and 30 days; minimums 30 and 7),
  so changing them needs every lead. ⏳ Circuits can only compare against
  block time (`blockTimeGte`/`blockTimeLt`), not read it: recording "last
  seen" and enforcing the notice must be built from those comparisons and
  checked in T1.
- **At most 7 leads.** The policy dialog and the contract both refuse an
  eighth. The cap keeps the "every lead approved" check a fixed-size loop in
  the circuit.
- **One-lead teams:** that lead's approval is enough, but it still goes
  on-chain and members still see it.

### 3.3 Contract sketch

Sketch only. ⏳ Not compiled; written and checked by compiling and running it
before T1.

```
ledger policy:      Bytes<32>                    // hash of the active policy
ledger leads:       Map<Bytes<32>, Bytes<32>>    // lead id -> next-secret commitment; at most 7
ledger members:     Map<Bytes<32>, Bytes<32>>    // member id -> next-secret commitment (mode "chain")
ledger bindings:    Map<Bytes<32>, Bytes<32>>    // id -> hash of current signing key
ledger proposals:   Map<Bytes<32>, Set<Bytes<32>>>   // proposal hash -> approving lead ids
ledger anchors:     Set<Bytes<32>>               // batch roots of anchored event ids (§6.3)
ledger tree:        HistoricMerkleTree<…>        // anonymous mode (§4.3)
ledger nullifiers:  Set<Bytes<32>>               // anonymous mode
ledger epoch:       Counter

circuit propose(h)          // witness: lead secret; id = hash(domain_lead, secret) in leads
circuit approve(h)          // same check; adds id to proposals[h]
circuit adopt(h)            // proposals[h] covers every current lead; sets policy or applies the lead change
circuit check_in()          // lead secret; refreshes the lead's last-seen; cancels a pending remove_inactive
circuit adopt_inactive(h)   // all other leads approved, notice period over, target never checked in
circuit add_member(id, next), remove_member(id)   // any one lead (mode "chain")
circuit rotate(new_id, new_next)   // witness: next secret; hash matches stored next commitment
circuit bind(key_hash)      // witness: own chain secret; records id -> key_hash
circuit anchor_batch(root)  // witness: own chain secret; caller is lead or member; root of up to 256 ids
circuit anchor_anon(event_id, nullifier)   // Merkle membership proof (§4.3)
```

- Every authorization uses a hash of a secret, never the caller's public key.
  That shortcut is a known insecure pattern in Compact.
- ⏳ To check: counting approvals against the current lead set inside a
  circuit (a loop bounded by 7), nested Map/Set, and
  `HistoricMerkleTree` path checks.

### 3.4 What this costs

- **Leads** need Notarize set up (wallet and DUST): a fee for deploying,
  proposing, approving, adopting and rotating.
- **Members** need no wallet in any mode. They read the chain through the
  indexer, and their contract calls (bind, rotate, anonymous posts) and all
  anchor batches are paid by the **team wallet** (§3.5).
- So every team, even one on a shared folder, needs internet access to check
  the policy. Events still flow without it, and Metis rechecks the policy
  when it's back online.

### 3.5 Team wallet (fee payer)

- A Midnight wallet that belongs to the team, not to a person. The leads fund
  it with tNIGHT; its NIGHT generates the DUST that pays fees.
- **Held by one fee payer**, named in the policy: a lead's Metis, or a relay
  started with `metis relay --fee-payer`. Its seed lives in that machine's
  keyring, like the Notarize seed. Changing the fee payer is a policy change
  (every lead approves), and the new payer gets a new wallet the leads fund.
  Members never hold the seed, so a removed member can't spend it.
- **What it pays:** anchor batches (§6.3), members' bind and rotate calls,
  and anonymous posts (§4.3). A member's Metis builds and proves the call, then
  sends the proven, unpaid transaction to the fee payer through the carrier.
  The payer adds the DUST fee and submits it. Leads' governance calls
  (propose, approve, adopt, check-in) stay on each lead's own wallet, so they
  are attributable.
- **What it refuses:** anything that isn't a call to this team's contract
  with a valid proof, and anything over the policy's quota
  (`fee_quota`: calls per member per day; anonymous posts are limited by
  nullifier, §4.3). The policy also sets a monthly cap; past it the payer
  stops and tells the leads.
- ✔ Checked on the local devnet (2026-11-21, `src/native/sponsor.rs`,
  test `devnet_sponsored_call`): a member with no NIGHT and no DUST proves
  and seals `anchor_batch` alone in intent segment 1; the payer proves and
  seals an intent of DUST spends in segment 2 and merges the two
  (`Transaction::merge`). Each intent's binding is checked on its own and
  fees on the whole transaction, so the merged transaction lands with
  `SUCCESS`. The payer refuses a transaction that calls another contract or
  an entry point it doesn't pay for.
- **Public:** one wallet paying all of the team's anchors and member calls.
  That links them to the team (already true through the contract) but not to
  any member.

---

## 4. Membership modes (part of the policy)

All three modes answer the same question for every event: *was this author a
member when it was written?*

### 4.1 Signed roster

- Any lead can certify or revoke a member by signing a `member.certify` or
  `member.revoke` event. A lead is valid when its identity is in the
  contract's `leads` and the key that signed is bound to it.
- Revocation names the member's last accepted `seq`. Later events are
  rejected even if back-dated.
- **Public:** only the team contract (leads, policy hash).

### 4.2 On-chain list

- Members are entries in the contract's `members`, added and removed by any
  one lead. Each member binds their signing key with `bind`.
- **Public:** the number of members, and when each was added, bound, rotated
  or removed. Not names, not keys (only hashes).

### 4.3 Anonymous (advanced option)

Hidden behind **Advanced** in the New Team Project dialog.

- Members' commitments are leaves of a Merkle tree in the contract. A member
  posts by calling `anchor_anon(event_id, nullifier)`, which proves "I own a
  leaf" without saying which. The event's `author` is the string `"anon"`;
  others accept it only if its id is anchored this way.
- The feed shows such events as **Anonymous member**. A nullifier per
  (member, task, kind) can limit actions to one each, for example one vote
  per sign-off.
- **Every anonymous event costs a fee**, since the chain does the check. The
  **team wallet** pays it (§3.5), so the paying wallet is the same for every
  member and links no post to anyone.
- **Quota without identity:** the nullifier is `hash(secret, day, k)` with
  `k` below the policy's daily limit, so each member can post at most that
  many anonymous events a day and nobody learns who posted which. ⏳ Check in
  T5.
- ⚠ **The carrier can still reveal the sender.** Anonymous posts don't go in
  the author's own folder directory. They go to a shared `anon/` directory
  under random file names, or to the relay's anonymous endpoint. A relay
  still sees IP addresses, and a sync provider may see which device wrote a
  file. The dialog says so; real anonymity against the relay needs Tor or
  similar.

---

## 5. Events

Everything a team shares is an **event** in an append-only log. Each author
has their own hash chain.

```json
{"v":1, "team":"<uuid>", "epoch":3,
 "author":"<identity id>", "key_gen":2, "seq":42, "prev":"<sha256 of event 41>",
 "time":"2026-11-20T14:02:11Z",
 "nonce":"<24 bytes>", "body":"<base64 XChaCha20-Poly1305 ciphertext>",
 "sig":"<Ed25519 by signing key key_gen>"}
```

- **id** = SHA-256 of the signed bytes. `prev` makes gaps and forks
  detectable; they show as a warning on that author.
- **time** is claimed by the author. It's labelled "sent at" unless the event
  is anchored, in which case the block time is shown too.
- Transports can see only `team`, `epoch`, `author`, `key_gen`, `seq` and
  sizes.

**Kinds**

| kind | by | content |
|---|---|---|
| `policy.propose` / `policy.reject` | lead | proposed policy bytes or prune request; reason |
| `member.certify` / `member.revoke` | lead (roster) | §4.1 |
| `member.join` | member | display name, exchange key, identity record |
| `key.rotate` | anyone | §2.2 |
| `key.epoch` | lead | the new team key, encrypted per member |
| `task.publish` / `task.edit` / `task.remove` | lead | task as the leads define it, with a stable `task_uuid` |
| `task.commit` / `task.release` | member | "I'll do this" / "not any more" |
| `task.status` | committed member, or a lead | `in_progress`, `blocked` (reason), `done`, `reopened` |
| `comment` | anyone | text (Markdown subset), optional `reply_to` |
| `attachment` | anyone | file name, size, SHA-256 of the plaintext, and the encrypted blob's id (§6.4) |
| `notarized` | anyone | proof file (NOTARIZE.md §6) |

The governance steps `approve` and `adopt` are contract calls, not events. Metis
reads them from the chain and shows them in the feed.

**Who owns what.** Leads own task definitions (the last valid edit by any lead
wins, and the feed shows who made it). A member owns their commitment and
reported status. Comments can't be edited; a later comment can replace them.
So there are no merges.

---

## 6. Transport: carrier plus anchoring

Event **bytes** travel by a **carrier** (folder or relay). The **chain holds
ids only**: governance always, other kinds as the policy's `anchor` says.

```rust
trait Carrier {
    fn publish(&self, event: &SignedEvent) -> Result<()>;
    fn put_blob(&self, id: &BlobId, ciphertext: &[u8]) -> Result<()>;
    fn fetch(&self, since: &Cursor) -> Result<(Vec<SignedEvent>, Cursor)>;
    fn get_blob(&self, id: &BlobId) -> Result<Vec<u8>>;
}
```

### 6.1 Shared folder

- `<folder>/metis-team-<uuid>/<author id, 16 hex>/<seq>.evt`, plus
  `blobs/<id>`.
- **Each person writes only their own directory, and files are never
  modified after they are written.** That makes Syncthing, Nextcloud, Dropbox
  or a network share safe here, unlike sharing the SQLite file.
- Metis watches the folder and rescans every minute. Metis itself makes no
  network calls for this (it still reads the chain, §3.4).

### 6.2 Relay server

- `metis relay --listen 127.0.0.1:8787 --data <dir>`, from the same binary,
  with HTTPS from a reverse proxy.
- `PUT /v1/teams/{team}/events`, `GET …/events?after=<cursor>` (long-poll),
  `PUT|GET /v1/teams/{team}/blobs/{id}`.
- The relay checks signatures and that the author is a lead or member (it
  reads the contract), but can't read bodies or blobs.

### 6.3 Anchoring (ids only)

- **In batches.** The fee payer (§3.5) collects the ids of events the policy
  says to anchor, every `batch_minutes` (default 10) or at 256 ids, whichever
  comes first. It builds a SHA-256 Merkle tree of them and calls
  `anchor_batch(root)`: **one fee per batch, not per event**.
- It then publishes an **anchor receipt** for each event through the carrier:
  `{event id, root, index, path, tx hash}`. Receipts are unsigned; anyone
  checks one by recomputing the root and finding it in the contract.
- Anyone holding the event can then prove it existed by that block, and
  nobody, not even a lead, can quietly drop it. Only roots go on-chain, so
  not even the number of events per batch is public.
- Anchored events show the block time in the feed. A missing anchor that the
  policy requires is flagged ("not anchored yet" while pending, an error after
  an hour).
- A missed batch (payer offline) is retried; events wait as "not anchored
  yet". Any lead can stand in as payer only through a policy change.
- ⏳ Fee per batch, measured on devnet before T4. With batching, anchoring
  comments becomes affordable, but it stays off by default.

### 6.4 Attachments: only encrypted

- A file is encrypted with the current team key (XChaCha20-Poly1305,
  streaming, 64 KB chunks), and only the ciphertext goes to the carrier as a
  blob. The `attachment` event carries the plaintext hash, so the receiver can
  check what they decrypted.
- **Metis never uploads a file it hasn't encrypted**, and nothing about the
  file except an anchored event id ever goes on-chain.
- Size limit from the policy (default 25 MB).

---

## 7. Retention and pruning

- Pruning is allowed only if the policy says so, only for events older than
  `min_age_days`, and **only after every lead approves the prune request
  on-chain** (§3.2).
- The adopted request (cut-off date, which kinds) is readable by every team
  member through the feed, and its hash is on-chain.
- The relay deletes only what an adopted request covers, after checking the
  contract itself. In a folder, each person's Metis removes its own old files
  once the request is adopted.
- **Kept regardless:** anchored ids on-chain, governance events, and members'
  local copies. Pruning frees carrier space; it doesn't rewrite history.

---

## 8. Data (SQLite)

```sql
CREATE TABLE identity (id INTEGER PRIMARY KEY CHECK (id = 1),
  identity_id BLOB NOT NULL, key_gen INTEGER NOT NULL, next_commit BLOB NOT NULL,
  name TEXT NOT NULL, created_at TEXT NOT NULL);   -- keys themselves: keyring only
CREATE TABLE teams (
  id INTEGER PRIMARY KEY, uuid TEXT NOT NULL UNIQUE,
  project_id INTEGER REFERENCES projects(id) ON DELETE SET NULL,
  role TEXT NOT NULL,                 -- lead | member
  policy BLOB NOT NULL,               -- active policy, exact bytes
  policy_hash BLOB NOT NULL, network TEXT NOT NULL, contract_address TEXT NOT NULL,
  created_at TEXT NOT NULL);
CREATE TABLE team_people (team_id, identity_id BLOB, name TEXT,
  role TEXT,          -- lead | member
  status TEXT,        -- invited | active | removed
  key_gen INTEGER, signing_key BLOB, last_good_seq INTEGER, last_seq INTEGER,
  PRIMARY KEY (team_id, identity_id));
CREATE TABLE team_keys (team_id, epoch INTEGER, key BLOB, PRIMARY KEY (team_id, epoch));
CREATE TABLE team_proposals (team_id, hash BLOB, kind TEXT, body BLOB,
  proposer BLOB, approvals TEXT, state TEXT,   -- open | adopted | rejected
  PRIMARY KEY (team_id, hash));
CREATE TABLE team_events (
  id BLOB PRIMARY KEY, team_id INTEGER NOT NULL, author BLOB NOT NULL, seq INTEGER,
  raw BLOB NOT NULL, body TEXT, kind TEXT, task_uuid TEXT, time TEXT,
  state TEXT NOT NULL,                -- valid | rejected | pending
  reason TEXT, read INTEGER NOT NULL DEFAULT 0,
  anchored_block INTEGER, anchored_time_ms INTEGER);
CREATE TABLE team_blobs (id BLOB PRIMARY KEY, team_id INTEGER, path TEXT, size INTEGER);
ALTER TABLE items ADD COLUMN team_uuid TEXT;
```

Backups include all team tables and team keys. They don't include signing keys
(keyring) or the identity root (the recovery phrase only).

---

## 9. UI

- **Project ⋮ → Make Team Project…**: the policy (§3.1), with membership mode
  (Signed roster / On-chain list / **Advanced:** Anonymous), carrier, what to
  anchor, retention, co-leads. It shows the fees and what becomes public.
  **Create** deploys the contract.
- **Preferences → Accounts → Teams**: identity (name, fingerprint, key
  generation), **Rotate Key…** (asks for the phrase), **Show Recovery
  Phrase** (only right after setup), teams list with role and sync state,
  **Leave**.
- **Team settings** (for leads): people, **Invite**, **Remove**, **Propose
  Change…**, open proposals with **Approve** / **Reject**, **Request
  Prune…**. Members see the same page read-only, with the policy and its
  history.
- **Task row and card**: initials chip for whoever committed, status pill
  (blocked shows red), anchor mark for anchored events.
- **Task details**: **I'll Do This** / **Release**, a status menu, an
  **Activity** thread with comments and attachments (open, save).
- **Sidebar → Activity**: one feed for all teams, plus per project. Filters:
  member, task, kind, governance, unread. Governance entries are pinned until
  adopted or rejected. Unverified events are counted with a details view.
- **Notifications**: new comments on your tasks, proposals waiting for your
  approval, and key rotations in your teams.

---

## 10. Privacy and trust: what users should know

- **Public on Midnight:** that the team exists, the number of leads (and of
  members in on-chain mode), policy hashes and when they changed, anchored
  event ids and when they were anchored, and the wallets that paid. Never
  names, contents, files or the policy itself.
- **Carrier operator** (sync provider or relay): who posts (by identity id),
  how much and when, never contents.
- A signature proves which key wrote an event, not who the person is.
- Unanchored event times are the authors' claims.
- Removing someone stops their new events and rotates the team key; it can't
  take back what they saw.
- Keep the recovery phrase offline. It is the only way to replace a stolen
  key.

---

## 11. Phases

| Phase | Content | Done when |
|---|---|---|
| **T0** | Identity, recovery phrase, pre-rotation, event format, signing, encryption, hash chains, verification rules, tables | unit tests: golden vectors, tampering, gaps, forks, rotation with `last_good_seq`, thief's events after rotation rejected |
| **T1** | Team contract: policy hash, up to 7 leads, propose/approve/adopt, inactive-lead removal, rotate, bind, `anchor_batch`; team wallet paying for someone else's proven call | compiled with full keys and executed; devnet end-to-end with 2 leads, including a stolen-key rotation and removing a lead |
| **T2** | Signed roster + folder + commit, status, comments + task thread + feed + governance in feed | two Metis instances sharing a folder against devnet: create, invite, commit, comment, propose, approve, adopt, rotate, remove (headless screenshots) |
| **T3** | Relay, encrypted attachments, pruning | same scenario through a local relay; relay refuses unsigned, non-member and unapproved prunes; plaintext never leaves the machine (test asserts it) |
| **T4** | On-chain list mode and batch anchoring with receipts | fees per batch measured and written here; anchored events show block time; receipts verify |
| **T5** | Anonymous mode (advanced) | Merkle proof, nullifier quota and team-wallet payment on devnet; posts from different members unlinkable on-chain |

### 11.1 Implementation steps

Each phase ends with its tests green and a commit. T0 and T1 can run in
parallel; everything after needs both.

**T0. Identities and events (Rust only, no network).**
1. `src/team/identity.rs`: identity root ↔ 24-word phrase, derivation of
   signing key *n*, exchange key *n*, chain secret *n* (domain-separated
   SHA-256 / HKDF), next-key commitments, identity id.
2. `src/team/event.rs`: event and body types, canonical bytes, Ed25519
   signing, XChaCha20-Poly1305 bodies per epoch, event id, hash chain.
3. `src/team/verify.rs`: acceptance rules: signature, known author and key
   generation, chain continuity, forks, revocation `last_good_seq`, rotation
   `last_good_seq`, epoch keys, lead-only kinds.
4. `src/team/rotate.rs`: `key.rotate` build and check; team-key epochs
   wrapped per member (X25519 + XChaCha20-Poly1305).
5. Store: the §8 tables (migration), backup/restore v4 including them.
6. Tests: golden vectors, tampering, gaps, forks, stolen-key rotation,
   wrong epoch, revoked author, backup round trip.

**T1. Team contract.**
1. `midnight/team/team.compact` with the §3.3 circuits, at most 7 leads;
   `build.sh --check` like the notary.
2. Prove on the local devnet that a third party can pay for a call someone
   else proved (§3.5), or switch to the fallback and say so here.
3. Rust: deploy and call through `src/native/` (generalise the notary call
   path to any compiled contract and circuit), state reads through the
   indexer, decoding of the team contract's ledger.
4. `metis team deploy|propose|approve|adopt|check-in|rotate|bind|anchor`
   for tests.
5. Devnet end-to-end: 2 leads, adopt a change, stolen-key rotation, remove
   a lead, inactive-lead notice cancelled and then run out.

**T2. First usable version (roster + folder).**
1. Folder carrier (§6.1) with a watcher and rescans.
2. Team sync engine: fetch, verify, store, apply to items (`team_uuid`),
   publish local changes; policy check against the chain.
3. Team setup: Make Team Project dialog, invite file, join, leave.
4. Tasks: publish/edit, I'll Do This/Release, status, comments.
5. UI: details thread, Sidebar → Activity with filters and unread, team
   settings page with proposals, notifications, status bar.
6. Two-instance end-to-end on devnet with headless screenshots.

**T3. Relay, attachments, pruning.**
1. `metis relay` (HTTP, long-poll, signature and membership checks).
2. Encrypted attachment blobs (64 KB chunks) on both carriers.
3. Prune requests, adoption, relay and folder deletion.
4. Tests: refusals, and an assertion that no plaintext reaches a carrier.

**T4. On-chain list and batch anchoring.**
1. Members in the contract: add/remove/bind through the team wallet.
2. Fee payer service: quotas, monthly cap, batching every 10 min or 256 ids,
   receipts.
3. Feed: block times, "not anchored yet", receipt checks.
4. Fees measured on devnet and written in §6.3.

**T5. Anonymous mode.**
1. Merkle leaves, `anchor_anon`, nullifier quota.
2. `anon/` folder drop and the relay's anonymous endpoint.
3. Devnet end-to-end; posts unlinkable on-chain.

**Release.** Preview run, README Teams section, CHANGELOG, security review.

---

## 12. Open questions

- None open. New ones go here as phases uncover them.

## 13. Decisions (2026-11-20, 2026-11-21)

- Everyone can replace a compromised key → pre-rotation (§2.2).
- Chain carries event ids only (§6.3).
- Attachments travel only encrypted (§6.4).
- More than one lead (§3).
- Anonymous membership is an advanced mode (§4.3).
- Pruning only when all leads agree. The team options are set at creation,
  change only with every lead's approval on-chain, and are visible to team
  members (§3, §7).
- A lead inactive for `inactive_days` can be removed by all the other leads
  after a visible notice period that the lead can cancel by acting (§3.2).
- At most 7 leads (§3.2).
- A shared team wallet pays anonymous posts, members' calls and anchor
  batches (§3.5, §4.3).
- Event ids are anchored in batches (§6.3).

## 14. As built (2026-11-21)

- **No `bind` circuit.** An identity's key log is self-certifying (its id is
  the hash of its inception), so the contract maps chain ids to identity
  ids and signing keys are checked against the key log. On-chain
  pre-rotation covers the chain secret; the key log covers signing keys.
- **Per-team chain secrets.** A person's chain id in a team is derived from
  their generation's chain secret and the team id, so the same person isn't
  linkable across teams on-chain.
- **Proposals carry a random nonce**, so an adopted proposal can't be
  replayed and the same change can be proposed again later.
- **Prover keys are downloaded, not built in or committed** (214 MB, 15 circuits): Metis
  embeds the verifier keys and ZKIR, and fetches a prover key on first use,
  checked against the hashes in `midnight/team/managed/team/keys/provers.sha256`.
- **Until the contract client lands**, a team's leads come from its local
  config (set at creation, or from the invite), and the relay trusts the
  first identity that posts to a team as its lead.
- **Member-only state lives in `team_tasks`** (the definition each device
  last synced), so co-leads don't overwrite each other's edits.
- **Relay access** is a per-team list on the relay (lead, member, pending,
  removed) that leads keep in line with the team on every sync; unknown
  identities can post only their join request.
- **Member calls are sealed before the payer sees them.** A member proves
  and seals their call without a wallet; the fee payer adds a DUST-only
  intent in another segment and merges (`Transaction::merge` sums binding
  randomness; each intent's binding is checked against its own segment).
  Proven on the devnet: an unfunded wallet's `anchor_batch` landed, paid
  by the team wallet, and calls to other contracts or entry points were
  refused. The payer pays only `rotate_member` and `anchor_anon`, within
  the policy's daily quota per member; the monthly cap isn't enforced yet.
- **Security review (2026-11-21), fixed:** keys come only from accepted
  `key.epoch` events (a replaced lead key could plant one); re-keying is
  decided from wraps, not claimed times; receipts count only from the fee
  payer; the relay checks sizes before reading bodies, caps concurrent
  requests, stores one event per pending identity and signs request
  bodies; backups and invites are owner-only; backdated commitments
  aren't applied; our own events found elsewhere move our log position.
- **Open points from the review:** anchor block heights and times are the
  fee payer's claim (the root itself is checked on-chain); the relay still
  trusts the first poster as lead even when the team has a contract;
  leads and members are read from an indexer without proofs (an honest
  indexer is assumed, as for Notarize); the payer secret derives from key
  generation 0, so a thief with device keys can anchor until the policy
  names a new payer.
- **Anonymous membership** extends the same contract: 9 reserved ledger
  slots keep the 11 original circuits byte-identical; removal zeroes the
  member's slot and resets the root history; the daily limit is changed
  by adopting a `prune` proposal naming `anon_limit_request(limit, seq)`.
- **Staged deploy.** All 15 operations don't fit one transaction (the node
  admits up to 75% of the 50,000-byte block budget). A team contract is
  deployed with as many operations as fit and a one-off maintenance key,
  then the rest are added and the authority is replaced by an empty
  committee in a second transaction: the contract ends immutable, as
  before. Devnet: an update after the end is refused (`KeyNotInCommittee`).
  The app reads only finished contracts and can resume a deploy that
  stopped halfway.
- **Release:** the prover keys of all 15 circuits must be published at
  `team-keys-v1` (or wherever `METIS_TEAM_KEYS_URL` points) before anyone
  outside development can use the on-chain features.


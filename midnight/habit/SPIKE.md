# H6 spike: zero-knowledge streak proofs

Status: spike done 2026-11-21. **Recommendation: GO**, with Poseidon leaves
(`habit_poseidon.compact`) and a fixed maximum of 8 weeks per proof. Details
in §6. Nothing here is deployed, wired into Metis or committed.

Claim to prove (docs/HABITS.md §9.2): *"this habit met its weekly target in N
consecutive weeks, and each week was sealed before it ended (+ grace)"*,
without revealing the habit's name, its days, or which weeks.

Files (all in `midnight/habit/`):

| File | What |
|---|---|
| `habit.compact` | The design with SHA-256 leaves (`persistentHash`) |
| `habit_poseidon.compact` | Same contract with Poseidon leaves and tag (`transientHash`), nothing else changed |
| `build.sh` | Compiles both with full ZK keys into `managed/<name>/`; `--check` recompiles and diffs |
| `test/harness.mjs` | Runs the compiled contract in-process (as in `midnight/team/test/harness.mjs`) |
| `test/habit.test.mjs` | 34 execution tests, run against both contracts |
| `test/bench.mjs` | k, key sizes, local ZKIR check, proving on the proof server, tampered proofs |

## 1. Why H5 (v1) seals can't carry over

They can't. A v1 leaf is `SHA-256(salt ‖ pad32("metis:habit:leaf:v1") ‖
SHA-256(canonical JSON))`. Opening it in a circuit means SHA-256 over
variable-length JSON (name, emoji, project) and parsing that JSON in the
circuit. Neither is realistic. Also, v1 seals sit in the notary contract's
`Set`, and a membership check there reveals the element, and nothing checks
the week against block time when it is recorded.

A v2 leaf can **sit next to** v1. When a week is sealed, Metis would keep
notarizing the v1 index as now (for one-week proof files) and also call
`seal` on the habit contract once per habit. Past weeks sealed only with v1
can't count toward a ZK streak.

## 2. Design

### 2.1 Leaf v2 (fixed-size fields)

```
leaf v2  = persistentHash([pad(32, "metis:habit:leaf:v2"), key, day, ticks, target])   habit.compact
leaf v2p = upgradeFromTransient(transientHash([pad(32, "metis:habit:leaf:v2p"),
                                key, day, ticks, target]))                            habit_poseidon.compact
```

| Field | Type | Meaning |
|---|---|---|
| `key` | `Bytes<32>` | Per-habit secret, random, never leaves the device |
| `day` | `Uint<32>` | The week's first day as a **civil date**, in days since 1970-01-01 |
| `ticks` | `Uint<8>` | Days ticked that week (0–7) |
| `target` | `Uint<8>` | The habit's weekly target that week (1–7) |

The SHA leaf's byte layout is pinned by a golden-vector test:
`SHA-256(pad32(domain) ‖ key ‖ day u32 LE ‖ ticks u8 ‖ target u8)`.

Choices:
- **Days, not seconds.** A week starts at local midnight. With seconds,
  consecutive week starts are 604800 ± 3600 s apart across a DST change, so a
  `+604800` check would break streaks twice a year. A civil-date day number
  is time-zone free, and consecutive weeks are exactly 7 apart. The deadline
  check treats the day as UTC midnight, and the grace period (2 days) covers
  time zones (±14 h) plus "sealed the next time Metis runs".
- **No salt.** The 256-bit secret key already makes the leaf hiding. The key
  must never be revealed. Revealing it would let anyone recompute every leaf
  of that habit by trying every week and the 7×7 possible ticks/target pairs.
  So a one-week proof should use a streak proof with count 1 (or the v1 file),
  never a v2 opening.
- **ticks and target, not a met flag.** The circuit computes "met", and the
  same leaf supports a "target ≥ X" claim (§2.3).

### 2.2 Ledger and `seal`

```
export ledger seals: HistoricMerkleTree<20, Bytes<32>>;   // the only field
```

One shared contract for all users (2^20 ≈ 1M seals). A shared tree is what
gives the anonymity set: a streak proof shows only that *some* leaves in the
tree are the prover's.

`seal(day)`, witness `seal_opening() → {key, ticks, target}`:
1. `blockTimeGte(day·86400)`: the week has started.
2. `blockTimeLt(day·86400 + 7·86400 + 172800)`: the week plus 2 days of grace
   has not ended.
3. It computes the leaf **in the circuit** from the disclosed `day` and the
   private opening, and calls `seals.insertHash(leaf)`.

Because the circuit builds the leaf from the same `day` it checked against
block time, any leaf in `seals` proves its own week was sealed in time.
Nothing needs to be checked later. `insertHash` (pre-hashed leaf) plus
`merkleTreePathRootNoLeafHash` in the proof saves one SHA-256 per week
compared with `insert`/`merkleTreePathRoot`.

**`seal` discloses:** the day and the leaf (a random-looking hash), plus the
wallet and time of the transaction. Not disclosed: the key, ticks, target or
habit. The seal transcript test checks that the key is not in the public
transcript. A wallet sealing every week shows it tracks *something*, as in
§9.1.

### 2.3 `streak4` / `streak8`

`streakN(count, min_target, not_before, nonce) → tag`. Witnesses:
`habit_key`, `first_day` (d0), `streak_root`, and per week `week_opening(i) →
{ticks, target}` and `week_path(leaf)`.

The circuit checks:
- `1 ≤ count ≤ N` and `1 ≤ min_target ≤ 7`.
- `seals.checkRoot(root)`: the root is the current root or any root in its
  history.
- For each slot `i < count`, unrolled N times: `ticks ≤ 7`,
  `target ≥ min_target`, `ticks ≥ target`. The leaf is rebuilt from
  `(key, d0 + 7i, ticks, target)`, and its path must give exactly `root`.
- `d0 + 7·(count−1) ≥ not_before`.
- It returns `tag = H("metis:habit:tag:v2", key, nonce)`.

Weeks are consecutive by construction: the circuit never takes a week's day
from a witness, only d0. "Same habit" comes from the single key used for
every leaf. Slots `i ≥ count` are skipped, so `streak8` proves any streak of
1 to 8 weeks. The cost follows N, not count (measured below).

**`streakN` discloses, and why:**

| Public | Why |
|---|---|
| `count` | It is the claim |
| `min_target` | Chosen by the prover. "Met a target of at least X days" is weaker or stronger depending on X; the verifier can demand a minimum |
| `not_before` | Chosen by the prover, a lower bound on the latest week's start ("the streak is recent"). It hides which weeks exactly. d0 itself is not disclosed |
| `nonce` | Chosen by the verifier. Stops replay: a proof for nonce A is useless to a verifier who asked for B |
| `tag` | Pseudonymous per (habit, nonce). The same verifier with the same nonce sees the same tag across proofs, so a coach can follow one habit week after week. Different nonces are unlinkable |
| the seals root | Needed for `checkRoot`. It shows roughly *when* the proof was made (tree size), not which leaves |

Not disclosed: the habit key, which leaves or slots, the days, ticks or
targets, d0, and whether any week was over target.

**No nullifiers.** Streak proofs are meant to be shown many times, and the
nonce plus tag handle replay. For seals, sealing the same week twice (for
example "met" and "not met") gains nothing. Ticks are your own word in any
case (§9 "What the chain can and can't prove"). A one-seal-per-(habit, week)
rule would cost a public nullifier `H(key, day)` and one more hash in `seal`.
It was not built.

## 3. What was compiled and executed

Compiler 0.36.1 (`compact compile +0.36.1`), `pragma language_version >=
0.28`, full ZK keys, runtime `@midnight-ntwrk/compact-runtime@0.21.0`.

```sh
cd midnight/habit
npm install          # compact-runtime 0.21.0, @midnightntwrk/ledger-v9 1.0.2, @midnightntwrk/zkir-v3 3.2.1
./build.sh           # both contracts, full keys (≈ 50 s on this machine)
./build.sh --check   # both: "reproducible with compiler 0.36.1" (keys byte-identical)
npm test             # 34 tests × 2 contracts: all pass (1 SHA golden vector skipped for Poseidon)
npm run bench                                   # SHA contract, proof server at 127.0.0.1:16300
HABIT_VARIANT=habit_poseidon npm run bench      # Poseidon contract
LOCAL_PROVE=1 RUNS=1 npm run bench              # also proves in-process with the zkir-v3 WASM prover
```

`compact format` was run on both sources. It changed only whitespace, and
keys and ZKIR were byte-identical after rebuilding.

**Execution tests** (`test/habit.test.mjs`), each run for both N = 4 and N = 8
and for both contracts:
- accept: N consecutive met weeks, among interleaved seals of another habit,
  returning the expected tag; shorter counts in the same circuit; a proof
  against an older root from the history (and the old paths fail against the
  new root);
- reject:
  - **gap week**: one week never sealed ("week not sealed"; the weeks after
    the gap still prove on their own);
  - **different habit**: one week sealed under another key, proved with
    either key;
  - **unmet week**: proved honestly it gives "week not met"; claiming more
    ticks or a lower target gives "week not sealed";
  - **not consecutive**: d0 shifted by 1 or by −7;
  - **week not in the tree**, even with a real path from another leaf;
  - **late seal**: `seal` refuses it ("sealed too late"), so the streak fails;
  - unknown root; target below `min_target`; latest week before
    `not_before`; count 0 or above N; target 0; more than 7 ticks;
- `seal`: accepted from the week's start to 7 days + grace − 1 s, refused 1 s
  before the start and at exactly 7 days + grace.

**Proof-level checks** (`test/bench.mjs`): the JS run only shows what the
generated JS asserts. To show that the **circuit** enforces the same rules,
each call's proof preimage was:
1. checked against the ZKIR locally (`zkir-v3 check`): ok;
2. proved on the local proof server (9.0.2). Every proof was created, and
   the server logged "proof ok" after verifying each one itself;
3. tampered in one private witness output, then checked and proved again.
   Every tampered preimage was **refused by both** the local checker and the
   proof server:

| Tampered witness output | Result (local check and proof server) |
|---|---|
| seal: ticks 4→5 | `Public transcript input mismatch` (the leaf no longer equals the disclosed one) |
| streak: last week ticks 4→5 (still met, but not the sealed leaf) | `Failed direct assertion` |
| streak: last week ticks 4→2 (unmet) | `Failed direct assertion` |
| streak: last week Merkle sibling changed | `Failed direct assertion` |
| streak: first day + 7 | `Failed direct assertion` |

This covers the used slots of `streak8` with count 4 as well, so the
`if (i < count)` branch is enforced in the circuit.

## 4. Numbers

Machine: 16 cores, 15 GB RAM, with the local devnet running. Proof server
`midnightntwrk/proof-server:9.0.2` in Docker, default 2 workers, no CPU
limit. The prover key is sent with each `/prove` request, as midnight-js'
`httpClientProvingProvider` does. Times are wall clock per request, 3 runs.
The first run includes loading parameters. Metis' own native prover
(NOTARIZE.md §12) uses the same Rust proving crates, so expect similar times
there (not measured).

### SHA-256 leaves (`habit.compact`)

| Circuit | ZKIR instr. | SHA-256 | Poseidon | k (rows) | Prover key | Verifier key | Proof | Prove, proof server | Prove, WASM in-process |
|---|---|---|---|---|---|---|---|---|---|
| `seal` | 60 | 1 | 0 | 13 (8 192) | 11.3 MB | 2 121 B | 5 420 B | 4.5–6.2 s | 58 s |
| `streak4` | 662 | 5 | 80 | 15 (32 768) | 45.1 MB | 2 121 B | 5 420 B | 15–20 s | 196 s |
| `streak8` count 8 | 1 282 | 9 | 160 | 16 (65 536) | 90.2 MB | 2 121 B | 5 420 B | 26–40 s | 416 s |
| `streak8` count 4 | same | | | 16 | 90.2 MB | | | 24–27 s | |

### Poseidon leaves (`habit_poseidon.compact`)

| Circuit | ZKIR instr. | SHA-256 | Poseidon | k (rows) | Prover key | Verifier key | Proof | Prove, proof server | Prove, WASM in-process |
|---|---|---|---|---|---|---|---|---|---|
| `seal` | 61 | 0 | 1 | 9 (512) | 0.45 MB | 1 353 B | 3 852 B | 0.5–0.6 s | 5 s |
| `streak4` | 667 | 0 | 85 | 12 (4 096) | 3.6 MB | 1 353 B | 3 852 B | 2.1–2.5 s | 29 s |
| `streak8` count 8 | 1 291 | 0 | 169 | 13 (8 192) | 7.1 MB | 1 353 B | 3 852 B | 3.9–5.0 s | 49 s |
| `streak8` count 4 | same | | | 13 | 7.1 MB | | | 4.1–4.5 s | 53 s |

How it scales:
- **SHA-256 is the cost.** Each in-circuit SHA-256 adds about 11 MB of prover
  key, and k goes up by one each time the SHA-256 count doubles. That matches
  the team contract (1 → 11 MB, 8 → 90 MB). The 20-level Poseidon Merkle
  path per week is cheap: 160 Poseidon hashes in `streak8` fit in k = 13.
- **Doubling N doubles the circuit**: k + 1, about 2× the key and 1.7–2× the
  proving time, in both variants. The cost follows N, not `count`.
- Proof size is constant per variant (5.4 KB or 3.9 KB).
- Fixed overhead: a tampered request is refused after IR execution and takes
  4–8 s for the SHA keys (Poseidon not timed). Much of that is likely
  uploading and deserializing the key, not proving.

**On-chain cost** (the runtime's `gasCost`, `RunningCost` units, the same for
both variants):
- `seal`: readTime 3.23e9, computeTime 8.82e9, bytesWritten 752, bytesDeleted
  2 396.
- `streakN`: readTime 0.51e9, computeTime 1.60e9, nothing written.

Not converted to DUST. Fees were **not** measured because nothing was
deployed.

## 5. What failed or surprised me

- **SHA-256 dominates everything.** The SHA design works, but `streak8` needs a
  90 MB prover key (to download on first use) and about 30 s per proof. The
  Poseidon variant is 13× smaller and 6–7× faster for the same logic.
- **The `HistoricMerkleTree` path is already Poseidon.** The ZKIR of both
  variants has `transient_hash` × 20 per week for the path. So the seal tree
  already depends on `transientHash` staying the same between this compiler
  and the ledger's on-chain tree hashing. Poseidon leaves add no new kind of
  dependency, even though the docs warn that transient hashes "may change
  across compiler versions". Recompiling also changes the verifier keys, so
  a new compiler means a new contract either way (see §7).
- **DST.** Week starts in seconds would break the "+604800" check at every
  DST change, hence civil-date day numbers.
- **Old-root proofs need old paths.** A path from the current tree does not
  match an older root (my first test got this wrong). The proof is easy
  against the current root, so Metis should always use the current root.
- **Node `fetch` got EPIPE** posting a 45 MB body right after the proof server
  answered 400 to the previous request: Node reused a connection the server
  had closed. `connection: close` fixed it, and curl was fine.
- `findPathForLeaf` is not used: the harness tracks each leaf's slot and calls
  `pathForLeaf(index, leaf)`. Metis has to record the slot (`firstFree` at
  seal time), or scan the tree.
- Asserts on witness-derived values (`target ≥ min_target`, the root
  comparison, `d0 + 7(count−1) ≥ not_before`) needed no `disclose()`. Only the
  ledger arguments, `blockTime*` arguments, the inserted leaf and the returned
  tag did.

## 6. Recommendation: GO (Poseidon leaves, N ≤ 8 per proof)

Reasons:
1. **It works and is sound as far as tested.** Every rejection case in the
   brief was rejected both in execution and at the constraint level, through
   the real proof server.
2. **It's cheap enough with Poseidon.** A seal costs one extra transaction per
   habit per week and proves in about 0.5 s. A streak of up to 8 weeks
   proves in about 4–5 s with a 7 MB prover key, which is close to what a
   Teams anonymous post costs today (22 MB key).
3. **Privacy is as intended.** Only count, the prover's chosen bounds, the
   verifier's nonce, a per-nonce tag and the root are disclosed, and the
   anonymity set is everyone's seals in one shared tree.
4. **The SHA variant is a fallback.** It also works, but it needs 90 MB of key
   and about 30 s for N = 8, and longer N becomes impractical (N = 16 would
   be about 180 MB and about 60 s, extrapolated).

Conditions and next steps before building:
- **Seal cost.** It is one transaction (DUST fee) per habit per week. Options:
  - a `seal4`/`seal8` circuit that seals several habits in one transaction.
    This is cheap with Poseidon, but not measured;
  - one seal per week for all habits, as a root over the habit leaves. This
    adds one hash and a short path per week to every streak proof.

  Measure the DUST fees on the devnet first.
- **Streaks longer than 8 weeks.** Either a bigger N (Poseidon N = 16 should be
  about k = 14, about 8–10 s, extrapolated, not measured), or several proofs
  for back-to-back windows. Chaining needs a link between them, for example
  disclosing a commitment to d0 that the next proof opens. Not designed.
- **How a verifier checks a proof.** Two options:
  - submit `streakN` as a transaction. The chain checks the proof and the
    root, the verifier finds it by nonce through the indexer, and the
    transaction costs a fee;
  - an off-chain proof file: the verifier checks the proof against the
    verifier key and public inputs, and checks the root against the
    contract's root history via the indexer.

  Neither was built. Off-chain verification of a single circuit proof outside
  a transaction was not tried, and I found no public TS API for it
  (in the ledger-v9 typings I only found verification inside transactions).
- Leaf v2 needs a per-habit secret key in the store (and in backups). Losing it
  loses the ability to prove past seals.

## 7. What I could not verify

- **DUST fees** for `seal` and `streakN`: nothing deployed, devnet not used.
  The `gasCost` numbers are runtime estimates of the on-chain execution cost
  only.
- **On-chain acceptance**: no transaction was built or submitted. Valid proofs
  were produced, and the proof server verified each one itself, but a full
  transaction (binding, fee, `checkRoot` against real chain state) was not
  exercised.
- **Proving time in Metis' native prover** (`src/native`): not measured. The
  numbers come from the proof server (same Rust crates) and from the zkir-v3
  WASM prover (single-threaded, about 10× slower).
- **Long-term stability of `transientHash`** across compiler or ledger
  versions. The argument that the Merkle tree already depends on it rests on
  the ZKIR contents, not on any documented guarantee. A new compiler changes
  the keys anyway, so plan a contract per compiler version, with old seals
  staying provable only against the old contract.
- **Extrapolated numbers** (N = 16, batched seal circuits) were not compiled.
- **Off-chain verification** of a streak proof file (see §6).
- **Anonymity in practice** depends on how many people seal into the shared
  contract. With few users, the timing and wallet of seal transactions may be
  enough to link a streak to a user. This is a deployment question, not tested.
- `/midnight-verify:verify` was not run as a separate pass. Its checks
  (compile, execute, ZKIR constraint check, real PLONK proving, tampered
  witnesses) were done directly, as listed in §3.

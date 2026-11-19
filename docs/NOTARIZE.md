# Notarize on Midnight: Design

> Opt-in. Prove that a task or project existed in a given form by a given time,
> without publishing its content.

Status: **design draft** (2026-11-19), branch `feat/midnight-notarize`. Phase N0 (offline) is built, on branch `feat/notarize-n0`. Nothing touches the network yet. The next phases are blocked on one decision: the Docker + Node dependency (§11.1).
Facts marked ✔ were checked against current sources or by running code on 2026-11-19.
Midnight changes quickly (wallet SDK, midnight-js and ledger all changed major versions in Nov 2026), so check them again before each phase.

---

## 1. What it does

1. On a task or project, the user picks **Notarize…**.
2. Metis freezes a **snapshot** of it (title, description, dates, labels, sub-tasks…), picks a random secret **salt**, and computes a 32-byte **commitment**.
3. Only the commitment goes on-chain, to a public Midnight notary contract. The snapshot and salt never leave the machine.
4. Metis records the transaction and its block. The task shows **Notarized · 19 Nov 2026 14:02**.
5. Later the user can **Export proof**: a small `.metis-proof.json` file with the snapshot, salt and transaction reference. Whoever receives it (a client, an employer, a reviewer) can check that the commitment is on-chain and that the block time is T. They can do that with `metis verify-proof`, or by hand with `sha256sum` and the public indexer.

Without the proof file, the on-chain value tells nobody anything about the task.

**Goals:** private by default, no network activity unless enabled, verifiable without trusting Metis, and minimal on-chain state and cost.

**Non-goals (v1):** proving properties of a snapshot without revealing it (that's idea 2, which this design keeps compatible), shared projects, mainnet, and a wallet UI beyond what notarizing needs.

---

## 2. Commitment format ✔

```
digest     = SHA-256(canonical snapshot bytes)                       32 bytes
domain     = "metis:notary:v1" as UTF-8, zero-padded to 32 bytes
salt       = 32 random bytes (OS CSPRNG), new for every notarization
commitment = SHA-256(salt ‖ domain ‖ digest)                         32 bytes
```

This is exactly Compact's `persistentCommit<Vector<2, Bytes<32>>>([pad(32, "metis:notary:v1"), digest], salt)`. That was verified by running the compiled circuit (Compact's `persistentHash`/`persistentCommit` are SHA-256, and the opening comes first). So a future circuit can recompute v1 commitments in zero knowledge, from the snapshot opening, to prove facts about a notarized snapshot (idea 2).

**Golden test vector** (produced by Compact 0.36.1 and matched by plain SHA-256):

| | hex |
|---|---|
| domain | `6d657469733a6e6f746172793a76310000000000000000000000000000000000` |
| salt | `000102…1f` (bytes 0..31) |
| digest | `2c7b1ebe11c52677a549978a2a0c3d5d0dde477f4ce3b56a4d738d5dcc14d117` (= SHA-256("metis")) |
| commitment | `ba5e69012d9b5dfb8396639c914a889a462830ae81a2afd8cbe1aaef5726e06c` |

**Why a salt:** task snapshots are short and guessable ("Pay rent"), so a bare hash could be brute-forced. With a secret 32-byte salt, the commitment hides the content and can't be matched against another commitment of the same content.

### Canonical snapshot (`metis.snapshot.v1`)

UTF-8 JSON, keys sorted, no insignificant whitespace, dates as ISO-8601 strings exactly as stored, `null` for absent values. The **exact bytes** are kept (in the database and in the proof file), so later edits to the task never affect verification and we never re-serialize to check.

```json
{"kind":"task","schema":"metis.snapshot.v1","task":{"added_at":"…","checked":false,"completed_at":null,
 "content":"Ship v1","deadline":null,"description":"…","due":"2026-11-30","labels":["work"],
 "priority":1,"subtasks":[{"checked":true,"content":"…","description":"…"}]},"taken_at":"2026-11-19T14:01:55Z"}
```

- **Task:** the fields above. Label names are sorted. Sub-tasks are included recursively, in display order. Attachments are listed by file name and SHA-256 of the contents (the files themselves aren't copied). ⏳ Decide whether to include attachment hashes in v1.
- **Project:** name, description, sections, and every task as above. Archived and completed tasks are included.
- Internal ids, colours, order indices and UI state are left out: they're not meaningful to a third party.

---

## 3. Contract ✔ (compiled with full ZK keys, executed in memory)

```compact
pragma language_version >= 0.28;
import CompactStandardLibrary;

export ledger commitments: Set<Bytes<32>>;
export ledger count: Counter;

export circuit notarize(c: Bytes<32>): [] {
  const pc = disclose(c);
  assert(!commitments.member(pc), "already notarized");
  commitments.insert(pc);
  count.increment(1);
}
```

- **One public, shared contract per network.** Anyone may notarize, with no owner or admin. The deployed address is a setting with a built-in default, because Preview gets wiped (it was relaunched on 7 Nov 2026).
- Prover key 224 KB, verifier 1.3 KB. Computing the commitment inside the circuit grows the prover key to 11.3 MB and gains nothing in v1, because the contract can't check the snapshot anyway.
- **Time comes from the block** that included the transaction, read from the indexer. A circuit can only compare against block time (`blockTimeGte`/`blockTimeLt`, in seconds). It can't read the time, so storing a time on-chain wouldn't add trust.
- **Abuse analysis:**
  - Anyone copying a pending commitment only creates the same entry. The original transaction then fails with `already notarized`, which Metis treats as "already recorded" and looks up.
  - Spam only costs the spammer and doesn't affect other entries. `count` therefore isn't a usage metric.
- Source will live in `midnight/contract/notary.compact`, with its compiled artifacts reproducible via `compact compile`. Pin compiler 0.36.1 and `@midnight-ntwrk/compact-runtime` 0.21.0.

---

## 4. Architecture

```
Metis (Rust)                                   Node 22 sidecar (TypeScript)        local Docker
┌──────────────────────────────┐  stdin/stdout ┌──────────────────────────┐        ┌───────────────────┐
│ notary.rs: snapshot, salt,   │  JSON-RPC     │ WalletFacade (seed)      │ HTTP   │ proof-server      │
│ commitment, SQLite records,  │◄────────────► │ midnight-js 5.0.x        │──────► │ :6300 (9.0.2)     │
│ proof export/verify          │               │ compiled notary contract │        └───────────────────┘
│                              │               └────────────┬─────────────┘
│ indexer.rs: GraphQL lookups ─┼───── HTTPS ───────────────►│ node RPC / indexer (preview)
└──────────────────────────────┘                            ▼
```

**Why a sidecar ✔:** there is no Rust end-user SDK. The official crates (`midnight-ledger`, `midnight-zkir`…) are low-level, with no wallet sync, DUST handling or transaction balancing. The supported path is TypeScript: `@midnight-ntwrk/midnight-js-*` 5.0.1, `wallet-sdk-facade` 5.0.1, `compact-runtime` 0.21.0, `ledger-v9` 1.0.2. A headless Node wallet from a seed is the documented pattern (`WalletFacade.init`, `MidnightWalletProvider.withWallet`). `midnight-node-toolkit` (Rust) exists but is described as not a production end-user wallet.

- **Sidecar** (`midnight/sidecar/`): one process, started on demand, line-delimited JSON-RPC over stdio with no listening socket. Methods:
  - `status` → network, synced?, address, balances (NIGHT, DUST)
  - `fundingInfo` → the address to send tNIGHT to, plus the faucet URL
  - `registerDust` → register NIGHT UTXOs for DUST generation
  - `notarize {commitment}` → `{txHash, blockHeight}`, or `{alreadyNotarized: true}`
  - `deploy` (development only) → a new contract address
  - `shutdown`
- **Verification is pure Rust** ✔: query the indexer's GraphQL (`contractAction(address, offset: {transactionOffset: {hash}})` → `transaction { hash block { height timestamp } }`, plus the contract `state` to check membership). It needs no Node, wallet or Docker, so anyone with Metis (or `curl`) can verify. Note: `Block.timestamp` is documented as a UNIX timestamp, but the live value is in **milliseconds**.
- **Proof server** ✔: `midnightntwrk/proof-server:9.0.2`, local only (there's no hosted prover; Midnight advises against remote proving). About 1.5 GiB RAM. Metis checks `GET :6300/health` and explains how to start it if it isn't running.
- **Network** ✔: default `preview` (`rpc.preview.midnight.network`, `indexer.preview.midnight.network/api/v4/graphql`). `preprod` needs a Blockfrost project token (a setting). `undeployed` (local devnet) is used for development and tests. Mainnet is out of scope for v1.
- **Seed custody:** generated by Metis on first enable, stored in the OS keyring (`keyring` crate; Secret Service on Linux), and handed to the sidecar over its stdin at start. It's never written to disk in plain text or put in an environment variable. The user can view and back it up from Preferences.

---

## 5. Data (SQLite)

```sql
CREATE TABLE notarizations (
  id INTEGER PRIMARY KEY,
  item_id    INTEGER REFERENCES items(id)    ON DELETE SET NULL,
  project_id INTEGER REFERENCES projects(id) ON DELETE SET NULL,
  snapshot   BLOB NOT NULL,          -- exact canonical bytes
  salt       BLOB NOT NULL,          -- 32 bytes, secret
  commitment BLOB NOT NULL UNIQUE,   -- 32 bytes
  network TEXT NOT NULL, contract_address TEXT NOT NULL,
  status TEXT NOT NULL,              -- pending | submitted | confirmed | failed
  tx_hash TEXT, block_height INTEGER, block_time_ms INTEGER,
  error TEXT, created_at TEXT NOT NULL
);
```

- Deleting a task keeps its notarizations (`SET NULL`). The proof is still valid and listed under Preferences → Midnight.
- **Backups include notarizations, salts included.** Without the salt a proof can never be produced again. That makes backups sensitive, which they already are, since they contain all tasks.
- Restore and Planify import leave the table alone except on full restore.

## 6. Proof file (`<title>.metis-proof.json`)

```json
{"format":"metis.proof.v1","network":"preview","contract":"<hex>","tx_hash":"<hex>",
 "block_height":174001,"block_time_ms":1795059852000,
 "salt":"<hex>","domain":"metis:notary:v1","commitment":"<hex>",
 "snapshot":"<base64 of the exact canonical bytes>"}
```

`metis verify-proof <file>` recomputes the digest and commitment, queries the indexer for the transaction and the contract's membership, and prints:

> ✔ Valid. "Ship v1" (task) existed in this form no later than block 174001, 19 Nov 2026 14:02 UTC, on Midnight preview.

The file includes a short README section explaining how to verify by hand (`sha256sum` and a `curl` to the indexer).

---

## 7. UI

- **Preferences → Accounts** (currently a placeholder) gains a **Midnight** row, which opens a page with:
  - an Enable switch (off by default) and the network
  - status: proof server, sync, address, NIGHT/DUST balances
  - **Get test funds** (opens the faucet with the address copied) and **Register for DUST**
  - recovery phrase (show/back up), contract address (advanced), and the list of notarizations
- **Task menu and details panel:** **Notarize…** opens a confirmation dialog showing what will be frozen, "only a fingerprint is published", and the estimated wait. It's disabled with a reason when Midnight isn't ready.
- **Details panel:** a Properties tile **Notarized** (date, block), **Export proof…**, and a "changed since" hint when the task now differs from the last snapshot.
- **Status bar:** a small indicator while a notarization is pending.
- Progress and errors use the existing toast system. Submission runs off the UI thread.

## 8. Privacy and trust: what users should know

- Public: a random-looking 32-byte value, the time, and the paying wallet address. All notarizations from one wallet can be linked to each other, though not to their content. ⏳ Optional: a fresh wallet per notarization (costs funding friction).
- Block time is set by the block author. The claim is "existed no later than block N (about time T)".
- A notarization doesn't prove authorship or truth, only that this exact content existed by then.
- Losing the database and all backups means losing the ability to prove; the on-chain record stays but can't be opened.

## 9. Phases

| # | Scope | Needs the network? |
|---|---|---|
| **N0** ✅ | `notary.rs`: canonical snapshot, salt, commitment (golden vector test), `notarizations` table + migration, backup/restore, proof export, offline checks in `verify-proof` | no |
| **N1** | `indexer.rs`: GraphQL lookup in Rust (HTTP client, new dependency), `verify-proof` complete against a known Preview transaction | read-only |
| **N2** | Contract in repo + sidecar (TS, pinned versions). End-to-end on a local devnet (`undeployed`): deploy, notarize, look up | local devnet |
| **N3** | Rust↔sidecar process management, keyring seed, Preferences page, Notarize dialog, details tile, status | — |
| **N4** | Deploy the shared contract on Preview, set it as the default, full manual run (fund → DUST → notarize → export → verify on another machine) | Preview |

**What N0 does, in detail:**
- `metis verify-proof <file>` checks the format, domain, hex and base64 fields, recomputes the digest and commitment, and names the task or project. The on-chain part comes in N1: it prints "not yet submitted" for a file without a transaction, and "not available yet (phase N1)" otherwise.
- `metis notarize --dry-run --task <id>|--project <id>` prints the snapshot and a commitment for it. Nothing is stored or sent.
- Proof files leave out `network`, `contract`, `tx_hash`, `block_height` and `block_time_ms` until the notarization has a transaction. That is always the case in N0.
- New rows record `network = "preview"` and an empty `contract_address` until a contract is set (N4).
- `taken_at` is UTC with whole seconds (`2026-11-19T14:01:55Z`). `due` and `deadline` are copied exactly as stored. Attachments are listed by file name only (§11.2). Sub-projects aren't included in a project snapshot.
- Backups are format version 3. Restoring a v3 backup replaces the table. Restoring a v1 or v2 backup, a Planify restore and "delete everything" keep existing notarizations, because their salts can't be recovered otherwise. Their links to the replaced tasks are cleared.
- Nothing calls `prepare` or `export_proof` outside tests yet. They are marked `expect(dead_code)` until N3 wires them to the UI.

Each phase ends with `cargo test`, clippy clean, and doc updates (DESIGN.md §1 non-goals, README "makes no network calls", which becomes "unless you enable Notarize").

## 10. Verification status (2026-11-19)

**Checked by running code** (scratch work outside the repo):

| What | How | Result |
|---|---|---|
| Notary contract (§3) | `compact compile` 0.36.1 with full ZK keys; in-memory test with `@midnight-ntwrk/compact-runtime` 0.21.0 | ✔ records a commitment, reads it back via the generated `ledger()` accessor, rejects a duplicate (`failed assert: already notarized`) |
| `disclose()` needed | Removed it and recompiled | ✔ compiler rejects `member`/`insert` without it |
| Commitment = `persistentCommit` (§2) | Pure circuit vs Node `sha256` | ✔ byte-for-byte match; golden vector recorded in §2 |
| `pad(32, "…")` | Same pure circuit | ✔ UTF-8 bytes followed by zeros |
| Indexer query shape (§4) | Query sent to the live Preview indexer | ✔ accepted by the schema; `Block.timestamp` returned in milliseconds |
| Preview endpoints (§4) | Live calls to node RPC and indexer | ✔ reachable |

**Checked against source and docs only** (not executed): no Rust end-user SDK; headless `WalletFacade` from a seed; DUST registration flow; local-only proof server `9.0.2` and its RAM needs; Preprod/mainnet need Blockfrost; circuits can only compare block time.

**Not tested yet:**
- Nothing has been deployed, to a local devnet or to Preview (N2/N4).
- Looking up a real notarization transaction and its block time (N1/N2).
- The fee charged when a duplicate commitment is rejected.
- Whether the test-token faucet can be called by a script.
- Wallet sync time and the full fund → DUST → notarize flow.

---

## 11. Open questions

1. **⏳ Decision pending: Docker + Node dependency.** Notarizing needs a local proof server (Docker, about 1.5 GiB RAM) and a Node 22 runtime. Is that acceptable for a "light" app, given it's opt-in? The alternative is a Rust-native path on the low-level ledger crates (`midnight-ledger`, `midnight-zkir`), which means rebuilding wallet sync and DUST handling: much more work, and unsupported.
2. **Snapshot scope:** should attachment file hashes be included in v1?
3. **Wallet per user vs per notarization** (linkability vs funding friction).
4. **Faucet automation:** whether the faucet can be called by a script is unverified. v1 assumes the user opens the faucet page.
5. **Fee on a rejected duplicate:** untested. Metis checks membership before submitting.

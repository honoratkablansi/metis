# Notarize on Midnight: Design

> Opt-in. Prove that a task or project existed in a given form by a given time,
> without publishing its content.

Status: **design draft** (2026-11-19), branch `feat/midnight-notarize`. Phases N0 (offline) and N1 (on-chain verification) are built, on branch `feat/notarize-n0`. Phase N2 (contract, sidecar, local devnet end to end) is built on branch `feat/notarize-a-sidecar`. The app itself still writes nothing to the chain: only a development command does, on a local devnet. N3 is blocked on one decision: the Docker + Node dependency (§11.1).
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
- Source: `midnight/contract/notary.compact`. `midnight/contract/build.sh` compiles it with compiler 0.36.1 (full ZK keys) into `midnight/contract/managed/notary/`.
- **The compiled artifacts are committed** (296 KB: JavaScript, ZKIR, prover and verifier keys, manifest). The sidecar needs them at run time, and the verifier key decides which contract a deploy creates, so every build must use the same bytes. Compilation is deterministic ✔: `./build.sh --check` recompiles into a temporary directory and fails on any byte of difference. Run it after changing the source or the compiler.
- The generated code needs `@midnight-ntwrk/compact-runtime` 0.21.0 (the sidecar pins it).
- A duplicate is rejected when midnight-js runs the circuit locally, before anything is proved or sent ✔ (0.5 s, no fee). Only a race (someone else's copy of the commitment lands first) fails on-chain.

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

- **Sidecar** (`midnight/sidecar/`) ✔: one Node 22 process, started on demand. Line-delimited JSON-RPC 2.0 over stdin/stdout: one request per line, one answer per line, no batches, no listening socket. stdout carries protocol lines only; logs go to stderr. Requests that send a transaction run one at a time. Methods:
  - `init {networkId, nodeUrl, indexerUrl, indexerWsUrl?, proofServerUrl, contractAddress?, dataDir, seed, allowDeploy?, syncTimeoutMs?, faucetUrl?}` → `{network, address, contractAddress}`. Must come first. `seed` is 32 bytes of hex. It's never logged, echoed in an error, or put in argv or the environment. `dataDir` holds the sidecar's encrypted private-state store; its password is derived from the seed. `indexerWsUrl` defaults to `indexerUrl` with `ws(s)://` and `/ws`.
  - `status` → `{network, address, contractAddress, synced, proofServer, balances: {night, dust}, unregisteredNightUtxos}`. Balances are decimal strings (smallest units).
  - `fundingInfo` → `{network, address, faucetUrl}`. The address is where to send tNIGHT.
  - `registerDust` → `{registered, txId}`. Registers every unregistered NIGHT UTXO for DUST generation. A first registration pays its fee from the DUST its NIGHT has made so far, so it may wait for that.
  - `notarize {commitment}` → `{txHash, txId, blockHeight, blockTimeMs?, feePaid?, timingsMs}`, or `{alreadyNotarized: true}`. It waits for sync, checks membership in the contract state first (no transaction for a known commitment), checks DUST and the proof server, then submits and waits until the transaction is in a block. A contract rejection "already notarized" also answers `{alreadyNotarized: true}`. `txHash` is what `verify-proof` looks up.
  - `deploy` → `{contractAddress, txHash, txId, blockHeight, …}`. Development only: refused unless `networkId` is `undeployed` or `init` set `allowDeploy`. Later calls use the new contract.
  - `shutdown` → `{ok: true}`, then the process stops its wallet and exits 0. Closing stdin does the same.
- **Errors** are JSON-RPC error objects. `data.code` is a stable name; `code` is its number: `PARSE_ERROR` -32700, `INVALID_REQUEST` -32600, `METHOD_NOT_FOUND` -32601, `INVALID_PARAMS` -32602, `INTERNAL` -32603, `NOT_INITIALIZED` -32001, `ALREADY_INITIALIZED` -32002, `NOT_SYNCED` -32010, `NO_FUNDS` -32011, `NO_DUST` -32012, `PROOF_SERVER_DOWN` -32013, `NETWORK` -32014, `NO_CONTRACT` -32015, `TX_FAILED` -32016, `NOT_ALLOWED` -32017, `SHUTTING_DOWN` -32018. Library failures are mapped by matching their text, which isn't a stable interface: unknown ones come back as `INTERNAL` with the original message.
- **Sidecar versions** ✔ (exact pins, public npm): `@midnight-ntwrk/midnight-js-*` 5.0.1, `@midnight-ntwrk/compact-runtime` 0.21.0, `@midnight-ntwrk/compact-js` 3.0.2, `@midnightntwrk/wallet-sdk` 2.0.1 (`wallet-sdk-facade` 5.0.1), `@midnightntwrk/ledger-v9` 1.0.2, `@midnightntwrk/onchain-runtime-v4` 4.0.2. Note the two npm scopes: midnight-js and the compact packages are `@midnight-ntwrk`, the wallet SDK and ledger are `@midnightntwrk`. The wallet is built the way midnight-js testkit 5.0.1 builds it: `WalletSeeds.fromMasterSeed`, `WalletFacade.init` with the default fork schedule, and ledger-v9 handlers for midnight-js's wallet and submission providers.
- **The sidecar ships with its `node_modules` (about 400 MB unpacked).** Packaging it for the AppImage and the Windows build is N3 work.
- **Verification is pure Rust** ✔ (N1, `src/indexer.rs`): query the indexer's GraphQL (`contractAction(address, offset: {transactionOffset: {hash}})` → `transaction { hash block { height timestamp } }`, plus the contract `state` to check membership). It needs no Node, wallet or Docker, so anyone with Metis (or `curl`) can verify. Note: `Block.timestamp` is documented as a UNIX timestamp, but the live value is in **milliseconds**.
  - `state` is the contract's state at the **end of the action's block** (indexer source). So membership means "existed no later than the end of block B".
  - The state is decoded with Midnight's own crates (`midnight-onchain-state` and friends). A byte search would be wrong: keys are stored with trailing zero bytes stripped.
  - **Trust:** verification relies on the indexer. Metis checks that its answer is about the right contract and transaction, but can't check that the indexer reports the chain honestly. Ask another indexer (`--indexer`) to cross-check.
- **Proof server** ✔: `midnightntwrk/proof-server:9.0.2`, local only (there's no hosted prover; Midnight advises against remote proving). About 1.5 GiB RAM. Metis checks `GET :6300/health` and explains how to start it if it isn't running.
  - On first use it downloads public parameters from `srs.midnight.network` (tens of MB, verified against hashes) into `MIDNIGHT_PP=/var/cache/midnight/zk-params`. Mount a volume there to keep them. Each circuit size needs its own file, fetched on first use: the notary circuit needs `bls_midnight_2p8`, so the first notarization can wait on a download. Without network access the request hangs for minutes, then fails.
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
 "block_height":174001,"block_time_ms":1795096920000,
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
| **N1** ✅ | `indexer.rs`: GraphQL lookup in Rust (`ureq`), state decoded with Midnight's crates, `verify-proof` complete; tested against a fake indexer and a known Preview transaction | read-only |
| **N2** ✅ | Contract in repo + sidecar (TS, pinned versions). End-to-end on a local devnet (`undeployed`): deploy, notarize, look up | local devnet |
| **N3** | Rust↔sidecar process management, keyring seed, Preferences page, Notarize dialog, details tile, status | — |
| **N4** | Deploy the shared contract on Preview, set it as the default, full manual run (fund → DUST → notarize → export → verify on another machine) | Preview |

**What N1 does, in detail:**
- `metis verify-proof [--offline] [--indexer <url>] <file>` runs the N0 checks first, then one GraphQL query to the network's indexer (`preview`, `preprod` through Blockfrost with `METIS_BLOCKFROST_TOKEN`, or `undeployed` on `localhost:8088`; `--indexer` overrides). Blocking HTTP with `ureq` and rustls, 30 s timeout. The token is never printed. The User-Agent is ureq's default: the Preview indexer answers 403 to any User-Agent containing "metis" (seen 2026-11-19).
- It checks the reply is about the proof's contract and transaction, decodes the state, and looks the commitment up in ledger field 0 (`commitments`). Then it prints `✔ Valid. "Ship v1" (task) existed in this form no later than block 174001, 19 Nov 2026 14:02 UTC, on Midnight preview.` and names the indexer it relied on.
- If the file records a different block or time, it warns: the indexer's values are the ones that count.
- Exit codes: 0 valid; 1 invalid (tampered file, transaction not found, commitment not in the state, a contract that isn't a notary, or a file without a transaction); 3 couldn't check (network, HTTP or GraphQL error, an answer about another contract or transaction, or a state format this Metis can't read: "update Metis"). `--offline` exits 0 when the file itself is sound.
- Timestamps that look like seconds (as documented) are converted, so a future indexer fix doesn't break verification.

**What N0 does, in detail:**
- `metis verify-proof <file>` checks the format, domain, hex and base64 fields, recomputes the digest and commitment, and names the task or project. (In N0 it then printed "not yet submitted" or "not available yet (phase N1)"; N1 replaced that with the on-chain check.)
- `metis notarize --dry-run --task <id>|--project <id>` prints the snapshot and a commitment for it. Nothing is stored or sent.
- Proof files leave out `network`, `contract`, `tx_hash`, `block_height` and `block_time_ms` until the notarization has a transaction. That is always the case in N0.
- New rows record `network = "preview"` and an empty `contract_address` until a contract is set (N4).
- `taken_at` is UTC with whole seconds (`2026-11-19T14:01:55Z`). `due` and `deadline` are copied exactly as stored. Attachments are listed by file name only (§11.2). Sub-projects aren't included in a project snapshot.
- Backups are format version 3. Restoring a v3 backup replaces the table. Restoring a v1 or v2 backup, a Planify restore and "delete everything" keep existing notarizations, because their salts can't be recovered otherwise. Their links to the replaced tasks are cleared.
- In N0 nothing called `prepare` or `export_proof` outside tests. N2's development command uses `prepare_on` (which records the network and contract) and `export_proof`.

**What N2 does, in detail:**
- `midnight/contract/`: the §3 contract, `build.sh` (compile, `--check` for reproducibility) and the committed artifacts.
- `midnight/sidecar/`: the sidecar (§4). `npm ci && npm run build` builds `dist/` and copies the contract artifacts into `dist/notary/`. `npm test` runs unit tests of the framing, validation and error mapping against a mock backend.
- `src/sidecar.rs`: a small Rust client that spawns `node dist/main.js` and speaks the protocol. N3 builds process management on it.
- `metis notarize --task <id> --dev-sidecar <main.js> --dev-config <file> [--out <file>]`: the whole flow from the CLI. It stores a notarization (`notary::prepare_on`, with network and contract), starts the sidecar with the init parameters from the file, sends `notarize`, records the transaction in the row (`confirmed`, or `failed` with the error), stops the sidecar and exports the proof. Refused unless the file's `networkId` is `undeployed`: the file holds a seed.
- `verify-proof` already reaches a local indexer with `--indexer <url>`. The built-in `undeployed` default stays `localhost:8088`.
- `midnight/devnet/`:
  - `compose.yml`: node 2.1.101 (`CFG_PRESET=dev`), indexer 4.4.101, proof server 9.0.2, on shifted ports so it runs beside other devnets: node `127.0.0.1:19944`, indexer `127.0.0.1:18088`, proof server `127.0.0.1:16300`. Start with `docker compose -f midnight/devnet/compose.yml up -d`.
  - **Genesis funds** ✔: the `dev` preset pre-funds the wallets whose master seeds are `00…01` to `00…04` (checked by syncing them: 250 M tNIGHT each in 5 UTXOs, already registered for DUST; `00…05` is empty). The same seeds as midnight-js testkit's local environment. They are public: devnet only.
  - `fund-wallets.sh [--out wallets.json] [--names A,B] [--amount 10000]`: from seed `00…01`, sends tNIGHT to new random wallets one transaction at a time, registers them for DUST and waits until they hold DUST (about 40 s each with 10,000 tNIGHT; with 100 tNIGHT the first DUST took 4 minutes). Writes `{"_note": …, "A": {"seed", "address"}}` with mode 0600. Wallets already in the file are reused.
  - `e2e.mjs`: the end-to-end test, below.
- **Running the end-to-end test:**
  ```sh
  docker compose -f midnight/devnet/compose.yml up -d     # wait until healthy
  midnight/devnet/fund-wallets.sh --names A               # once
  nix-shell --run 'node midnight/devnet/e2e.mjs'          # builds the sidecar and metis, then tests
  ```
  `WALLETS` and `WALLET` pick another wallets file and name; `METIS_BIN` skips `cargo build`; `NODE_URL`, `INDEXER_URL` and `PROOF_SERVER_URL` override the endpoints. It runs the sidecar as a child process (init, deploy, notarize, repeat → `alreadyNotarized`, shutdown), then imports one task into a throwaway `METIS_DATA_DIR`, runs `metis notarize --dev-sidecar`, and checks `metis verify-proof` says ✔ Valid with the real block. It also checks that a tampered snapshot, a never-submitted commitment and an unknown transaction all fail with exit code 1, and that the seed appears in no output. Exit code 0 means everything passed.
- **Deployed devnet contract:** each e2e run deploys a fresh notary contract and prints its address. The devnet is disposable, so no address is a default. The last run (2026-11-19) deployed `fb9f99b509e3d9ced3a7716de22355167236a8d4800052144669d73ec03da4d2`.
- **Measured** on that run (local devnet, warm proof server):

  | Step | Time |
  |---|---|
  | Wallet sync from scratch (new process) | 18 s |
  | Deploy | 23 s |
  | Notarize, total | 23.5 s |
  | … proving the call | 0.6 s |
  | … balancing (adds the DUST fee, with its own proof) | 3.4 s |
  | … submission to inclusion | 19 s |
  | Repeat (membership check only) | 0.06 s |
  | `metis notarize --dev-sidecar`, process start to recorded row | 42 s |

  Fees paid, as the indexer reports them: deploy 568,981,329,984,197 SPECK, notarize 191,827,852,011,339 SPECK.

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
| State decoding (N1) | `src/indexer.rs` tests on states made by the compiled contract under `compact-runtime` 0.21.0, and a live Preview state | ✔ members found, non-members not, a key ending in `0x00` found and its `0x01` neighbour not; the live state decodes |
| N1 lookup (§4) | Ignored test `live_preview_lookup` against the Preview indexer | ✔ known `ContractCall` found at block 179926, timestamp in ms, state decodes; unknown transaction → `null` |
| `verify-proof` end to end | Test against a local fake indexer | ✔ valid, not found, not a member, GraphQL errors, HTTP 500, wrong contract |
| Contract artifacts reproducible (N2) | `build.sh --check` | ✔ two compiles are byte-identical; keys match the scratch build |
| Genesis funds on the dev preset (N2) | Synced seeds `00…01`, `00…02`, `00…05` on the local devnet | ✔ 250 M tNIGHT each for `01`/`02`, registered for DUST; `05` empty |
| Funding and DUST registration (N2) | `fund-wallets.sh` for six wallets | ✔ transfer, registration and DUST accrual; a first registration waits for its own fee |
| Sidecar end to end (N2) | `e2e.mjs` on the local devnet, sidecar as a child process | ✔ init, sync, deploy, notarize, repeat → `alreadyNotarized`, error codes `NO_CONTRACT` and `INVALID_PARAMS`, shutdown; seed not in any log |
| Real notarization verified (N2) | Same run: `metis notarize --dev-sidecar`, then `verify-proof --indexer` | ✔ Valid with the real block; the recorded block and time match the indexer's; tampered, never-submitted and unknown-transaction proofs fail |
| Duplicate commitment (N2) | Sidecar's `notarize` path without the membership check | ✔ rejected during local execution in 0.5 s; nothing proved or sent, so no fee |
| Missing proof-server parameters | Run with the parameter download blocked | ✔ answered `PROOF_SERVER_DOWN` after the proof server gave up (about 5 minutes) |

**Checked against source and docs only** (not executed): no Rust end-user SDK; local-only proof server `9.0.2` and its RAM needs; Preprod/mainnet need Blockfrost; circuits can only compare block time. (The headless `WalletFacade` and the DUST flow are now executed, above.)

**Not tested yet:**
- Anything on Preview (N4): deploy, sync time on a long chain, the faucet, fees.
- The race where another copy of a commitment lands first and ours fails on-chain. The sidecar maps it to `alreadyNotarized` (unit-tested with a mock), but the fee and the exact error weren't observed.
- Whether the test-token faucet can be called by a script.
- `NOT_SYNCED`, `NO_DUST`, `NO_FUNDS` and `NETWORK` against real failures (unit-tested with a mock backend only).
- The sidecar on Windows.

---

## 11. Open questions

1. **⏳ Decision pending: Docker + Node dependency.** Notarizing needs a local proof server (Docker, about 1.5 GiB RAM) and a Node 22 runtime. Is that acceptable for a "light" app, given it's opt-in? The alternative is a Rust-native path on the low-level ledger crates (`midnight-ledger`, `midnight-zkir`), which means rebuilding wallet sync and DUST handling: much more work, and unsupported.
2. **Snapshot scope:** should attachment file hashes be included in v1?
3. **Wallet per user vs per notarization** (linkability vs funding friction).
4. **Faucet automation:** whether the faucet can be called by a script is unverified. v1 assumes the user opens the faucet page.
5. **Fee on a rejected duplicate:** answered for the usual case: rejected locally, no fee (N2). The on-chain race is still untested. Metis checks membership before submitting anyway.
6. **⏳ Decision pending: User-Agent.** On 2026-11-19 the Preview indexer's load balancer answered HTTP 403 to any User-Agent containing "metis", in any case (`metis/0.1.0` → 403, `notary/0.1.0` → 200). For now Metis sends ureq's default (`ureq/<version>`). Options: keep it, pick another name, or report it to Midnight.
7. **Reply size.** Every check downloads the contract's whole state, which grows with each notarization. Replies are capped at 64 MB. Revisit before N4, for example by asking the indexer for less or by checking a Merkle-tree contract instead of a set.
8. **CI not yet run with the Midnight crates.** The Windows build relies on `AWS_LC_SYS_PREBUILT_NASM=1` (from the aws-lc-sys docs), and neither the Windows nor the Ubuntu 22.04 build has been run with these dependencies. Confirm with a manual workflow run before the next release.
9. **Rootless Docker and the proof server's downloads.** On the development machine (rootless Docker), containers on the compose network lost outbound DNS and HTTPS for a while, so the proof server couldn't fetch its parameters and exited or hung. The parameters had to be fetched on the host and copied in. Users may hit the same: N3 should name it when proving times out, and the docs should show how to fill the cache.

---

## 12. Option D: notarize through the user's browser wallet ✔ (local devnet, test wallet)

Branch `feat/notarize-d-lace`. Metis holds no seed and runs no wallet, prover, Node or Docker. The user's browser wallet (Lace, or any wallet with the Midnight DApp Connector API 4.x) proves, pays the fee and submits. Metis only computes the commitment and checks the result with the indexer.

### How it works

1. Metis stores the notarization (`notary::prepare_on`, as in N2).
2. It starts a small HTTP server on `127.0.0.1`, on a random port, for this one notarization (`src/connector.rs`). It opens the system browser at `http://127.0.0.1:<port>/notarize?token=<64 hex>`.
3. The page (`midnight/connector/`) finds the wallets under `window.midnight`, and the user picks one. It calls `connect(networkId)` and checks `getConfiguration().networkId`.
4. The page reads the contract state through the wallet's indexer and stops early if the commitment is already there.
5. It builds the `notarize` call with midnight-js 5.0.1 (`submitCallTx`) and the compiled contract, which is bundled into the page. Keys and ZKIR come from Metis under `/zk/`.
   - Proving goes through the wallet: `dappConnectorProofProvider` → `getProvingProvider`.
   - Balancing and the fee go through `balanceUnsealedTransaction`, and submission through `submitTransaction` (`dappConnectorWalletProviders`).
   - All three come from `@midnight-ntwrk/midnight-js-dapp-connector-proof-provider` 5.0.1. Nothing had to be written by hand.
6. Before the wallet submits, the page sends Metis the transaction hash (`POST /submitting`), and Metis records the row as `submitted`. So if the page is closed after that, Metis still knows what to look for.
7. When the transaction is in a block, the page posts `/done` and says the user can close it.
8. Metis doesn't take the page's word for it. It looks the transaction up with the indexer (N1's `contract_action` and `commitment_in_state`) and only then marks the row `confirmed`, with the indexer's block and time. Then it exports the proof file.

The ledger's `Transaction.transactionHash()`, which the page computes before submitting, equals the hash the indexer reports ✔ (checked in every e2e run).

### Server and security

- **Plain `std::net`, no new crate.** One thread per connection (at most 32), `Connection: close`, 16 KB header limit and 64 KB body limit. It only has to serve one local page and a few JSON posts, so an HTTP crate wasn't worth adding.
- **Token:** 32 random bytes from the OS, new for every notarization. Every request needs it, in the query (`?token=`) or in an `X-Metis-Token` header. It's compared in constant time. The page sends it as a header, and the HTML has it written into its script URL.
- **Host must be `127.0.0.1:<port>`.** That stops DNS rebinding.
- **POSTs need `Origin: http://127.0.0.1:<port>` and `Content-Type: application/json`.** Requests with `Sec-Fetch-Site` `cross-site` or `same-site` are refused, and no CORS headers are ever sent. So another web page, or another port on 127.0.0.1 (same-site, but a different origin), can't drive the session even if it learned the token.
- **Only this session is served.** After `/done` or `/failed`, every request gets 410 Gone. When Metis stops waiting, the server is gone.
- **Response headers:** `Cache-Control: no-store`, `Referrer-Policy: no-referrer` (so the token never leaks in a Referer), `nosniff`, and `X-Frame-Options: DENY`. The page also gets a CSP: scripts and WebAssembly from itself only (`'wasm-unsafe-eval'`), network requests to Metis and to any http(s)/ws(s) URL. The indexer is whichever one the wallet is configured with, so Metis can't list it in advance.
- **Integrity of the keys:** the page pins the SHA-256 of `contract-manifest.json` at build time (`FetchZkConfigProvider` with `verify: 'require'` and `expectedManifestHash`). So it refuses keys that don't match the contract it bundles. Metis builds the artifacts into its binary (`include_bytes!`, 230 KB).
- **Opening the browser:** with the OS's own opener (`xdg-open`, `open`, or `rundll32 url.dll,FileProtocolHandler` on Windows; not `cmd /c start`, which interprets characters in the URL). That's three lines per platform, so no `open`/`webbrowser` crate. If it fails, Metis prints the URL.
- **What the page reports, and how Metis handles it:**

  | Case | Page | Metis |
  |---|---|---|
  | No wallet in the browser | says so, with a Lace link and **Check again**; reports a status | keeps waiting until the timeout or the page is closed |
  | User declines (connect, or signing/fee) | `REJECTED` (DApp Connector `Rejected`/`PermissionRejected`) | row `failed`, exit 1 |
  | Wallet on another network | `WRONG_NETWORK` (from `connect`, or from `getConfiguration`) | row `failed`, exit 1 |
  | Commitment already on-chain | `ALREADY_NOTARIZED` | row `failed`, exit 1 |
  | No such contract | `NO_CONTRACT` | row `failed`, exit 1 |
  | Not enough DUST | `NO_FUNDS` (`InsufficientFunds`) | row `failed`, exit 1 |
  | Page closed or reloaded | `POST /closed` (`keepalive`) | before submitting: gives up after 15 s unless the page comes back (a reload); after submitting: checks with the indexer |
  | Nobody finishes in time (`--timeout`, default 600 s) | shows a countdown | before submitting: `failed` "timed out"; after: checks with the indexer |
  | Submitted but the indexer doesn't show it within 180 s | — | row stays `submitted` with a note, exit 3 |

  midnight-js wraps a wallet's rejection in `ProviderFailedError` and drops the connector's `code`. So the page wraps the wallet and remembers the last error it threw, and classifies that error first.

### The page bundle

- `midnight/connector/`: TypeScript, with exact pins: midnight-js 5.0.1 (`contracts`, `dapp-connector-proof-provider`, `fetch-zk-config-provider`, `indexer-public-data-provider`, `protocol`, `types`, `utils`), `@midnightntwrk/dapp-connector-api` 4.1.0, `@midnightntwrk/ledger-v9` 1.0.2, `compact-runtime` 0.21.0 and `compact-js` 3.0.2. The build uses esbuild 0.28.2.
- `npm ci && npm run build` writes `dist/`:
  - `notarize.html`: 3 KB.
  - `notarize.js`: one ES module, 1.06 MB minified, 0.38 MB gzipped.
  - The ledger-v9 and onchain-runtime-v4 WebAssembly: 10.6 MB + 1.5 MB, about 5.3 MB gzipped.
  - `files.json`: the list Metis serves.
- **Built at build time, not committed.** It's 13 MB of generated binaries, reproducible from the pinned lockfile. Metis reads `dist/` at run time: from `--page-dir`, else `$METIS_CONNECTOR_DIR`, else `connector/` next to the executable, else the source tree. Size doesn't matter over loopback. Shipping it (embedded with `rust-embed`, or next to the binary) is N3 work.
- **Two build details:**
  - The Midnight WASM packages are wasm-bindgen "bundler" builds (`import * as wasm from "x.wasm"`). A small esbuild plugin turns each one into a module that fetches the file (keeping `?token=`), instantiates it with its imports, and re-exports its exports, using top-level await. `instantiateStreaming` is needed because Chrome refuses synchronous compiles over 8 MB on the main thread.
  - midnight-js's two dynamic imports, both for the ledger-8 runtime (`./v8.js`, `./engine.js`), are replaced by a module that throws. Bundled, they made esbuild wrap the shared modules in lazy async initialisers, which deadlocked on the WASM's top-level await (the page hung with no request made). The build prints what it replaced. Node's `assert`, needed by `@subsquid/scale-codec` under the wallet SDK's address format, gets a 3-line shim.
- `npm test` (vitest 5.1.1) runs unit tests of wallet discovery, icon sanitising, error classification and the Metis client. `npm run typecheck` runs `tsc --noEmit`.

### CLI (development)

```sh
metis notarize --task <id> --browser --network undeployed --contract <hex> \
  [--indexer <url>] [--timeout <secs>] [--no-open] [--page-dir <dir>] [--out <file>]
```

Unlike `--dev-sidecar`, it isn't limited to `undeployed`, because there is no seed to protect: the user confirms in their own wallet. `--indexer` is needed for the shifted devnet ports. `--no-open` prints the URL (`page http://127.0.0.1:…`) instead of opening it; the e2e test uses it. The URL holds the token, so treat it as a secret until the session ends.

### Running the end-to-end test

```sh
cd midnight/connector && npm ci
export PLAYWRIGHT_BROWSERS_PATH=$(nix-build '<nixpkgs>' -A playwright-driver.browsers --no-out-link)
WALLETS=/path/to/wallets.json WALLET=D nix-shell ../../shell.nix --run 'node e2e/e2e.mjs'
```

- **What it does:**
  - Syncs the funded devnet wallet, deploys a fresh notary contract (unless `CONTRACT` is set), and imports one task into a throwaway `METIS_DATA_DIR`.
  - For each scenario, it starts `metis notarize --browser --no-open` and opens the printed URL in headless Chromium.
  - It checks the page, Metis's exit code and output, the proof file, and `metis verify-proof`.
- **Options:** `METIS_BIN` skips `cargo build`. `ONLY=happy,token,…` picks scenarios. `VERBOSE=1` shows Metis's and the page's output.
- **The test wallet** (`e2e/wallet-bridge.mjs`): testkit-js 5.0.1's `DAppConnectorWalletAdapter` runs in Node, seed-backed and proving in-process with zkir-v3. It's offered to the page as `window.midnight["metis-test-wallet"]` by a Playwright init script, and every call goes through `exposeBinding`.
  - Bytes and bigints cross the bridge as `{$bytes}`/`{$bigint}`.
  - `getProvingProvider(keyMaterialProvider)` keeps the page's key provider in the page, and Node reads keys back with `page.evaluate`. The `ProvingProvider` stays in Node behind a handle.
  - Errors are rebuilt in the page with their DApp Connector `type`/`code`/`reason`.
  - A `behaviour` option makes the wallet decline (at connect or at balancing) or sit on another network.
- **Browser on NixOS:** Playwright's own downloaded browsers don't run on NixOS. What works is `playwright-core` pinned to **1.56.1**, the version of nixpkgs' `playwright-driver`, with `PLAYWRIGHT_BROWSERS_PATH` set to nixpkgs' `playwright-driver.browsers` (chromium revision 1194, Chromium 141.0.7390.37, headless shell). Elsewhere, `npx playwright-core install chromium` into a cache dir, or `CHROMIUM=/path/to/chrome`.
- **Last run (2026-11-19, wallet D, 140 s in all, exit 0):**
  - Wallet sync 32 s. Deploy 24.5 s, contract `ef1dd96c8973424ea6ad5efd8526a2b13e1f898bcf7d814fc4759d301de89b35`.
  - **Happy path:** ✔, 36 s from `metis` start to the confirmed row, block 1439.
    - page open 1.8 s, connect and checks 1.6 s
    - proving in the wallet 8 s (in-process WASM, warm parameter cache)
    - balancing with the DUST fee 3.6 s
    - the wallet's `submitTransaction` until it returned 20 s
    - indexer confirmation 1 s
    - `verify-proof` ✔ Valid.
  - **Token:** wrong or missing token 403 (page, `/session`, `/zk/…`). POST without Origin 403. A cross-origin page holding the token was blocked.
  - **User declines** at connect, and at balancing after proving: `REJECTED`, exit 1, nothing submitted.
  - **Wrong network**, from `connect` and from `getConfiguration`: `WRONG_NETWORK`, exit 1.
  - **No wallet:** the page says so and Metis is told. When the page is closed, Metis gives up after the 15 s grace (exit 1).
  - **Timeout** with nobody opening the page: exit 1, and the server is gone.
  - The seed appears in no output or testkit log.
- `cargo test` covers the server (token, Host, Origin, `Sec-Fetch-Site`, content type, 409 on a second transaction, 410 after the end, file names) and `confirm` against a fake indexer.

### Manual test with real Lace

This can't be automated reliably (a browser extension, its own UI and approvals). Procedure:

1. Install Lace from https://www.lace.io/ in Chrome or Chromium, create or restore a wallet, and enable Midnight in Lace's settings.
2. **Network:** use Preview (`--network preview`), which Lace documents.
   - The local devnet is uncertain: Lace's docs contradict each other about `undeployed`.
   - If Lace offers a custom or local network, its defaults are node `localhost:9944` and indexer `localhost:8088`. Our devnet is on **19944 / 18088 / 16300**, so either enter those ports or start a devnet on the default ports.
3. **Proving:** Lace uses a proof server at `localhost:6300` by default. Either run one (`docker run -p 6300:6300 midnightntwrk/proof-server:9.0.2`, or the devnet's on 16300 if Lace lets you set the URL), or turn on Lace's WASM prover (opt-in in its settings).
4. Fund the Lace wallet with tNIGHT (Preview faucet) and wait until it has DUST.
5. Have a notary contract on that network, and run:
   ```sh
   metis notarize --task <id> --browser --network preview --contract <hex>
   ```
   Metis opens the default browser. Use the one with Lace, or pass `--no-open` and paste the URL. It must be `http://127.0.0.1:…`: Lace injects only into http(s) pages, not `file://` or embedded webviews.
6. **Expected:**
   - The page shows the task title and lists "Lace (API 4.x)".
   - Click it. Lace asks to connect, then to approve the transaction and its fee.
   - The page shows "Notarized in block N…".
   - Metis prints `✔ notarized in block N … confirmed by the indexer` and writes the proof.
   - `metis verify-proof <file>` says ✔ Valid.
7. **Also try:**
   - Reject in Lace: the page shows `REJECTED` and Metis exits 1.
   - Lace on another network: `WRONG_NETWORK`.
   - Close the tab before approving: Metis gives up after 15 s.

### Limits and what's unverified

- **Not run against real Lace.** Unknown:
  - Lace's actual `apiVersion` string (the page needs major 4).
  - Its error codes for a rejection.
  - Whether it injects on `127.0.0.1` pages.
  - Whether its `getProvingProvider` works with these keys.
  - Whether its `balanceUnsealedTransaction` takes this transaction.
  - Its devnet support.
- **The indexer must allow CORS** for the page's origin. The devnet's indexer 4.4.101 does ✔. Preview's indexer is unverified.
- **Paths not exercised end to end:** "page closed after submitting" (Metis then confirms by the announced hash) and `ALREADY_NOTARIZED`/`NO_CONTRACT`/`NO_FUNDS` from a real wallet. They're covered by unit tests and code review only.
- **Proving is the wallet's business.** With Lace's default (a local proof server), the user still needs a proof server. Only Lace's WASM prover makes Option D Docker-free.
- **The wallet picks the transaction's TTL.** The DApp Connector takes none (midnight-dapp-connector-api#102).
- **Shipping the page** (13 MB) with the app, and a GUI entry point, are N3 work.

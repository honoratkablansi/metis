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

## Option E: midnight-node-toolkit instead of the sidecar (branch `feat/notarize-e-toolkit`)

**What it is.** Metis runs Midnight's `midnight-node-toolkit` (a Rust CLI from the midnight-node repo, `util/toolkit`) as child processes, instead of the Node sidecar. It works end to end on the local devnet ✔. Code: `src/toolkit.rs`, `metis notarize --toolkit` in `src/cli.rs`, `midnight/devnet/e2e-toolkit.mjs`, `midnight/devnet/toolkit-docker.sh`.

**One notarization is four toolkit runs** (`src/toolkit.rs`):
1. `show-address --coin-public`: the wallet's coin public key.
2. `contract-state`: the notary's current state, read from the node.
3. `generate-intent circuit … notarize <commitment>`: the toolkit hands this to **toolkit-js** (Node), which runs the compiled circuit and writes an unproved intent. A known commitment fails here with `failed assert: already notarized`, before anything is proved or paid. Metis maps it to "already notarized".
4. `send-intent --log-json`: syncs the wallet, proves, adds the DUST fee (paid by the same wallet), submits, and waits for finalization. Metis reads the transaction hash from the `SENDING` log line and requires a later `FINALIZED`.

The toolkit doesn't report the block. Metis asks the indexer (`indexer::contract_action`, retried for 60 s), then records `confirmed` with block and time. The output is log lines, not a result document: Metis parses JSON log lines and two strings, which is not a stable interface.

**Versions ✔ (checked against source and by running them):**
- Node 2.1.101 ships toolkit **2.1.101** (release asset `midnight-node-toolkit-2.1.101-linux-amd64.tar.gz`, SHA-256 matches `SHA256SUMS`; image `midnightntwrk/midnight-node-toolkit:2.1.101`). It speaks ledger 9 and the 2.1.101 node. But its toolkit-js only knows Compact up to 0.35.0, and its in-process prover only reads ZKIR v2. Compact 0.36 emits ZKIR v3, so local proving of the notary panics (`expected one of 'ir-source[v2-generic]' or 'ir-source[v2]', got 'ir-source[v3-generic]'`). Proving through the proof server (`--proof-server`, 9.0.2) works.
- **Toolkit 3.0.0** (midnight-node `main`, unreleased) adds ZKIR v3 local proving and a `compact-0.36.0` toolkit-js variant. It exists only as the `latest-main` Docker image (Rust 1.100 and git dependencies make a source build here impractical). Tested: `latest-main` of 2026-11-19, `sha256:b24a57ff…22da`, git `ea5b729714ad`. Node 2.1.200-rc.2 does not have it either.
- toolkit-js must match the compiler: Metis sets `COMPACTC_VERSION=0.36.0`. The notary's 0.36.1 output runs on that variant (both use `compact-runtime` 0.21.0). `0.36.1` itself is refused as unsupported.
- toolkit-js loads the contract through a TypeScript config file. Metis writes it into its cache with absolute paths (`notary.config.ts`); toolkit-js compiles it once (about 20 s) and reuses the `.js` while the `.ts` is unchanged.

**What was run:**
- Native: the 2.1.101 release binary (patched with `patchelf` for NixOS: it links glibc, OpenSSL 3 and libgcc dynamically) plus toolkit-js built from midnight-node `main` (`50f4c96c`, `npm ci && npm run build`, 2 min + 1 min, public npm only). Proving through the proof server.
- Docker: the 3.0.0 image through `midnight/devnet/toolkit-docker.sh`, which makes it look like a local binary. Proving in-process. Rootless Docker with `--network host` reaches the devnet on `127.0.0.1` here ✔. The image brings Node 24 and toolkit-js. The ZK parameters are mounted read-only from the host cache (the container can't download them). The toolkit runs as the container's root, which rootless Docker maps to the calling user, so cache files stay the user's.

**Running the end-to-end test** (devnet up, wallet funded):
```sh
# native toolkit, proof server
TOOLKIT=/path/to/midnight-node-toolkit TOOLKIT_JS_PATH=/path/to/toolkit-js \
  WALLETS=/path/to/wallets.json nix-shell --run 'node midnight/devnet/e2e-toolkit.mjs'
# Docker image (toolkit 3.0.0), in-process proving
TOOLKIT=$PWD/midnight/devnet/toolkit-docker.sh PROVE=local \
  WALLETS=/path/to/wallets.json nix-shell --run 'node midnight/devnet/e2e-toolkit.mjs'
```
It deploys a notary with the toolkit (`generate-intent deploy`, `send-intent --dest-file`, `contract-address`, `generate-txs … send`), runs `metis notarize --toolkit` on a throwaway task, checks the stored row and `verify-proof` (✔ Valid; tampered, never-submitted and unknown-transaction proofs exit 1), sends the same commitment again (must fail locally with `already notarized`), and checks the seed is in no output. `WALLET` defaults to `E`; `METIS_BIN` skips `cargo build`.

**Results (2026-11-19, local devnet, both runs ALL PASSED, wallet E):**

| Step | Native 2.1.101, proof server | Docker 3.0.0, in-process |
|---|---|---|
| Deploy: intent (compiles the TS config) | 23.6 s | 22.6 s |
| Deploy: wallet sync from scratch (~1150 blocks) + build | 22.1 s | 20.3 s |
| Deploy: submit to finality | 17.6 s | 18.1 s |
| `metis notarize --toolkit`, start to recorded row | **59.0 s** | **78.0 s** |
| … coin key / contract state | 0.1 s / 5.1 s | 1.0 s / 7.0 s |
| … intent (first run compiles the TS config) | 22.7 s | 23.8 s |
| … sync, prove, balance, submit, finality | 29.9 s | 46.1 s |
| Repeat (state + local circuit run, first run compiles) | 27.6 s | 37.6 s |
| Notarize fee (indexer) | 174,392,522,782,925 SPECK | 176,296,287,213,091 SPECK |

Contracts deployed: `67713b4a…963d` (native) and `793e6a6a…6f5f` (Docker). With the config already compiled, the intent step takes about 12 s, so a warm notarization is about 45 s natively. The sidecar does it in 23.5 s (§9) because it keeps a synced wallet in memory and checks membership in 0.06 s; every toolkit run starts cold and replays the blocks since its cache.

**Seed handling.** The toolkit takes seeds only as arguments (`--seed`, `--funding-seed`): there is no environment variable, file or stdin option in 2.1.101 or 3.0.0. Any local user can read a process's arguments (`/proc/<pid>/cmdline`), and with Docker the seed is also in the `docker run` arguments. That is unacceptable outside a development machine. Fixing it needs a toolkit change (for example `env = "MN_FUNDING_SEED"` on the clap argument, a one-line change upstream). Also: `--funding-seed` defaults to the public genesis seed `00…01` when omitted; Metis always passes it. Metis keeps the seed in its dev config (mode 0600), never prints it, and removes it from any toolkit output it shows. The toolkit's wallet cache (`<cacheDir>/ledger`, coins and DUST state per seed hash) is not encrypted; Metis puts it in a 0700 directory.

**Compared with option A (sidecar):**
- **Dependencies.** Node is still needed: toolkit-js runs every contract call. So the user needs the toolkit binary (140 MB stripped, 220 MB as shipped, 45 MB compressed; Linux amd64/arm64 only, no Windows or macOS release) plus toolkit-js (567 MB with its seven compiler variants, about 360 MB with one) plus Node 22+. That is more than the sidecar (about 400 MB). With the proof server it also keeps Docker. With in-process proving it needs toolkit 3.0.0, which today means the 1.45 GB Docker image, so Docker again.
- **Stability.** The toolkit's PRD says it is "not a production end-user wallet" and "not a public API": the CLI is a soft contract, internal to Midnight. Its replay trusts the node (proof-erased, state root compared). Metis parses log lines. The 2.1.101 binary and its toolkit-js disagree on Compact support, so a matched pair for Compact 0.36 isn't released yet.
- **Speed.** Slower per notarization (45–78 s against 23.5 s) and no cheap membership check. Each first sync replays the chain from genesis through the node; on Preview's long chain that may take many minutes (unmeasured; 3.0.0 adds indexer-based sync, untested).
- **What it does better.** No wallet code of ours, deploy works, and with 3.0.0 proving needs no proof server.
- **Verdict:** not a better path for users than A. Its seed-on-argv design rules it out for production until the toolkit reads seeds another way. It is useful as an independent devnet tool (deploying, checking a contract).

**Not verified:** Preview or any long chain (sync time, indexer sync in 3.0.0); the toolkit on Windows/macOS (no releases); failure modes (no DUST, node down, pool rejection) beyond a non-zero exit; whether the maintenance authority key the toolkit-js deploy sets (shown by `contract-state`) is kept anywhere; a source build of the toolkit (not attempted: shared target dir and disk).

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

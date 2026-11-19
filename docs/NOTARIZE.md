# Notarize on Midnight: Design

> Opt-in. Prove that a task or project existed in a given form by a given time,
> without publishing its content.

Status: **design draft** (2026-11-19), branch `feat/midnight-notarize`. Phases N0 (offline) and N1 (on-chain verification) are built, on branch `feat/notarize-n0`. Phases N2 (contract, sidecar, local devnet end to end) and N3 (Notarize in the app) are built on branch `feat/notarize-a-sidecar`. Notarize is off by default; turned on, the app notarizes through the sidecar. Option A (Node sidecar + Docker proof server) is the one built; the decision in §11.1 still stands for release.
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
  - `shutdown` → `{ok: true}`, then the process stops its wallet and exits 0. Closing stdin does the same (after finishing what's in flight), and so does a broken stdout pipe.
  - Notification `submitted {commitment, txHash, txId}` (N3): sent during `notarize`, just before the transaction is handed to the node. Metis records the hash at once, so if either side stops before the block, the transaction can still be looked up. The hash is the ledger's `transactionHash()`, the same one the indexer reports (checked in the N3 end-to-end test).
- **Errors** are JSON-RPC error objects. `data.code` is a stable name; `code` is its number: `PARSE_ERROR` -32700, `INVALID_REQUEST` -32600, `METHOD_NOT_FOUND` -32601, `INVALID_PARAMS` -32602, `INTERNAL` -32603, `NOT_INITIALIZED` -32001, `ALREADY_INITIALIZED` -32002, `NOT_SYNCED` -32010, `NO_FUNDS` -32011, `NO_DUST` -32012, `PROOF_SERVER_DOWN` -32013, `NETWORK` -32014, `NO_CONTRACT` -32015, `TX_FAILED` -32016, `NOT_ALLOWED` -32017, `SHUTTING_DOWN` -32018. Library failures are mapped by matching their text, which isn't a stable interface: unknown ones come back as `INTERNAL` with the original message.
- **Sidecar versions** ✔ (exact pins, public npm): `@midnight-ntwrk/midnight-js-*` 5.0.1, `@midnight-ntwrk/compact-runtime` 0.21.0, `@midnight-ntwrk/compact-js` 3.0.2, `@midnightntwrk/wallet-sdk` 2.0.1 (`wallet-sdk-facade` 5.0.1), `@midnightntwrk/ledger-v9` 1.0.2, `@midnightntwrk/onchain-runtime-v4` 4.0.2. Note the two npm scopes: midnight-js and the compact packages are `@midnight-ntwrk`, the wallet SDK and ledger are `@midnightntwrk`. The wallet is built the way midnight-js testkit 5.0.1 builds it: `WalletSeeds.fromMasterSeed`, `WalletFacade.init` with the default fork schedule, and ledger-v9 handlers for midnight-js's wallet and submission providers.
- **Sidecar bundle** (N3). `npm run bundle` (in `midnight/sidecar/`) builds `bundle/` with esbuild: `main.js`, a dozen chunk files, the WebAssembly the Midnight packages load (`wasm/`), classic-level's native addon for the current platform (`native/`), and the notary keys and zkir (`notary/`). It needs no `node_modules`; Node 22 is still required. It's about 32 MB unpacked and 12 MB as tar.gz (9.8 MB as tar.xz), against about 270 MB for the production `node_modules` (63 MB as tar.gz with `dist/`). It starts in about 4 s instead of about 16 s. Code splitting is required: a single-file bundle broke `deploy` (esbuild drops lazy inits of `sideEffects: false` modules reached by a dynamic import). The contract's generated JavaScript is built in, so `--artifacts` only changes where keys and zkir are read from. `--all-platforms` copies classic-level's addons for every OS. It passed the devnet sidecar test (`SIDECAR_MAIN=…/bundle/main.js SIDECAR_ONLY=1 node midnight/devnet/e2e.mjs`) from a directory with no `node_modules`, on Linux x64 only. Putting it into the AppImage and the Windows build (as `sidecar/` next to the binary, where Metis looks first) is not done yet.
- **Verification is pure Rust** ✔ (N1, `src/indexer.rs`): query the indexer's GraphQL (`contractAction(address, offset: {transactionOffset: {hash}})` → `transaction { hash block { height timestamp } }`, plus the contract `state` to check membership). It needs no Node, wallet or Docker, so anyone with Metis (or `curl`) can verify. Note: `Block.timestamp` is documented as a UNIX timestamp, but the live value is in **milliseconds**.
  - `state` is the contract's state at the **end of the action's block** (indexer source). So membership means "existed no later than the end of block B".
  - The state is decoded with Midnight's own crates (`midnight-onchain-state` and friends). A byte search would be wrong: keys are stored with trailing zero bytes stripped.
  - **Trust:** verification relies on the indexer. Metis checks that its answer is about the right contract and transaction, but can't check that the indexer reports the chain honestly. Ask another indexer (`--indexer`) to cross-check.
- **Proof server** ✔: `midnightntwrk/proof-server:9.0.2`, local only (there's no hosted prover; Midnight advises against remote proving). About 1.5 GiB RAM. Metis checks `GET :6300/health` and explains how to start it if it isn't running.
  - On first use it downloads public parameters from `srs.midnight.network` (tens of MB, verified against hashes) into `MIDNIGHT_PP=/var/cache/midnight/zk-params`. Mount a volume there to keep them. Each circuit size needs its own file, fetched on first use: the notary circuit needs `bls_midnight_2p8`, so the first notarization can wait on a download. Without network access the request hangs for minutes, then fails.
- **Network** ✔: default `preview` (`rpc.preview.midnight.network`, `indexer.preview.midnight.network/api/v4/graphql`). `preprod` needs a Blockfrost project token (a setting). `undeployed` (local devnet) is used for development and tests. Mainnet is out of scope for v1.
- **Seed custody** (built in N3, `src/seed.rs`): 32 random bytes, generated on first start, stored in the OS keyring (`keyring` 4.2, its `v1` stores: Secret Service over zbus on Linux, Keychain, Credential Manager) as hex, service `dev.metis.Metis`, account `midnight-wallet-seed`. It's read back after saving, so a keyring that drops writes is caught before anyone funds the address. It goes to the sidecar in `init` over stdin only; never to disk in plain text, argv, the environment or a log. The recovery phrase is the 24-word BIP-39 encoding of those bytes (`bip39` crate). It restores the wallet in Metis (Preferences → Restore From Phrase); it is not a Lace phrase, because Lace derives its seed from the words with BIP-39's PBKDF2 step.
  - **No keyring** (a headless session without a Secret Service, a refused or locked keyring): Notarize refuses to start and says so ("no OS keyring is available…"). It never falls back to a file by itself.
  - **Development and tests only:** `METIS_DEV_SEED_FILE=<file>` points at a file holding a seed's hex (mode 0600 checked on Unix). It replaces the keyring on `undeployed` only; on any other network Metis refuses to start while it's set. Metis never writes that file.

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

## 7. UI (built in N3)

- **Preferences → Accounts → Midnight** (`src/notarize_ui.rs`):
  - Notarize switch (off by default) and the network (Preview, Preprod, Local devnet).
  - Status: the sidecar (running, starting, restarting in N s, stopped after an error, with the reason and **Try Again**), proof server, sync, address (copy button), tNIGHT and DUST balances, **Refresh**. Refreshed every 20 s while on.
  - Wallet: **Get Test Funds** (copies the address, opens the faucet; on a devnet it says to send tNIGHT yourself), **Register for DUST** (enabled while some NIGHT isn't registered), **Recovery Phrase** (a warning, then the 24 words and Copy), **Restore From Phrase**.
  - Notarizations, newest first (50 at most): title, network, status or date and block, **Export Proof…** for confirmed ones, **Retry** for failed ones.
  - Advanced, per network: contract address, node, indexer and proof server URLs, Blockfrost token (Preprod). Empty means the built-in default.
- **Notarize…** in the task menu (the row's ⋮ and the details panel's ⋮) and **Notarize Project…** in a project's ⋮ menu. Hidden while Notarize is off; greyed out with the reason when it's not ready (no contract, proof server down, syncing, no tNIGHT, no DUST, sidecar error). The dialog says what gets frozen (title, description, dates, priority, labels, number of sub-tasks and attachment names; for a project, its sections and tasks), that only a fingerprint is published and what is public, that it usually takes under a minute plus a DUST fee, and mentions an earlier notarization. Its Notarize button is disabled with the reason when not ready, next to a button to the Midnight page.
- **Details panel:** a **Notarized** tile (next to Deadline): the latest confirmed date and block, "Changed since …" in front when the task now differs from that snapshot (`taken_at` aside), "Pending…", the failure, or "Not notarized". Its menu has **Export Proof…** per confirmed notarization, **Notarize…** and **All Notarizations**. Shown when Notarize is on or the task has notarizations.
- **Export Proof…** asks where to save `<title>.metis-proof.json` (starting in Documents). Without a file dialog (no desktop portal) it saves into `<backups>/proofs/` and says where.
- **Status bar:** "Notarizing…" (or "Notarizing N…") while a row is pending, submitted or being sent; it opens the Midnight page.
- **Toasts:** start ("Notarizing “…”… This usually takes under a minute."), success ("Notarized “…” · date (block N)"), and every error as the advice in §9 "What N3 does".
- Menus gained greyed-out entries with a reason (`MenuItem::disabled`).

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
| **N3** ✅ | Rust↔sidecar process management, keyring seed, Preferences page, Notarize dialog, details tile, status | local devnet |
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

**What N3 does, in detail:**
- **Settings** (`settings.json`, `notarize`): `enabled` (default false), `network` (`preview` default, `preprod`, `undeployed`; an unknown name reads as Preview instead of resetting the file), per network `contract_address`, `node_url`, `indexer_url`, `proof_server_url` (empty: built-in default), `blockfrost_token` (Preprod), and `node_path` / `sidecar_path`. While `enabled` is false nothing is started or polled: no sidecar, no keyring access, no network.
- **Where things are:** `node` is the setting, then `METIS_NODE`, then `node` on `PATH`; it must be version 22 or newer (`node --version`). The sidecar is the setting, then `METIS_SIDECAR`, then `sidecar/main.js` next to the binary, then `../lib/metis/sidecar/main.js`, then the repository's `midnight/sidecar/dist/main.js` (development). Built-in endpoints: Preview's public node and indexer; Preprod through Blockfrost (unverified); `undeployed` on the standard local ports. The proof server defaults to `http://127.0.0.1:6300`. The sidecar's data goes to `<data dir>/midnight/<network>/`.
- **Process management** (`src/notarize.rs`, `Notary`): one per configuration; a settings change replaces it. The sidecar starts on the first call (in practice the first status check, right after enabling): checks Node, loads or makes the seed, spawns `node main.js` with stderr captured into the log (and its last 40 lines kept for errors), sends `init`. Calls may overlap: `src/sidecar.rs` now has a reader thread that hands each answer to its call by id and passes notifications on. A failed start or a crash waits 2 s, then 4 s, 8 s… up to 5 minutes before the next attempt; errors a retry can't fix (no Node, no sidecar, no keyring, bad settings, `INVALID_PARAMS`) stop it until the user changes something or presses Try Again. Method time limits: `init` 5 min, `notarize` and `registerDust` 20 min, others 60 s. On quit the app asks the sidecar to stop (3 s, then kill); if Metis dies, the sidecar sees its stdin close, finishes what's in flight and exits.
- **All blocking work runs on GPUI's background executor**; results come back to the UI thread, which owns the database. A 1 s loop runs while Notarize is on: it records `submitted` notifications, refreshes the status every 20 s (every 3 s while the wallet syncs), and every 30 s resumes unfinished rows.
- **Rows:** `pending` (stored, no transaction known), `submitted` (hash known from the `submitted` notification), `confirmed`, `failed` (with the reason). An error before the hand-over fails the row (Retry sends the same commitment again); an error or crash after it keeps it `submitted`. "Already notarized" with a known hash is looked up; without one the row fails with an explanation, since no proof can be made.
- **Resume** (at start and every 30 s): `submitted` rows of the current network and contract are looked up through the indexer (the N1 query: the transaction and the commitment in the contract's state); found means `confirmed` with the indexer's block and time. Not found after 75 minutes (past the sidecar's one-hour TTL), or `pending` rows, are sent again, but only while the wallet is ready, and the sidecar checks membership first, so a commitment already on-chain is never sent twice. Rows of other networks or contracts are left alone.
- **Errors as advice:** each sidecar code gets a sentence: `NOT_SYNCED` (try again in a minute), `NO_FUNDS` (Get test funds), `NO_DUST` (Register for DUST and wait), `PROOF_SERVER_DOWN` (the `docker run` line, and the rootless-Docker parameter download problem of §11.9), `NETWORK`, `NO_CONTRACT` (set it under Advanced), `TX_FAILED`. A 20-minute `notarize` timeout names the parameter download too. No keyring, no Node, Node too old and a missing sidecar have their own messages.
- **`metis notarize --task <id> | --project <id> [--out <file>]`** (without `--dev-sidecar`) runs the same code as the dialog: settings, seed store, `Notary`, readiness check (it waits up to 3 minutes for the wallet to sync), `prepare`, `notarize`, records, proof export. `metis notarize --resume` runs the resume step. Both record `submitted` hashes as they arrive.
- **Tests:** unit tests for the settings (defaults, old files, per-network values, lenient network), the seed store (in-memory store, no keyring, a keyring that forgets, BIP-39 test vector and round trip, the dev seed file's permissions and network rule), the sidecar client (overlapping calls, notifications, exit and timeout), the process manager against a fake sidecar in shell (on-demand start, the seed sent once and only in `init`, backoff that doubles then restarts, crash detection, four threads starting one process, no keyring never launching), configuration, error messages, the records and resume plan, lookups against a fake indexer, and `changed_since`.
- **Running the app's end-to-end test:**
  ```sh
  nix-shell --run 'node midnight/devnet/e2e-app.mjs'     # same devnet and wallets as e2e.mjs
  ```
  It deploys a contract (or uses `CONTRACT`), writes a throwaway `settings.json` and a 0600 seed file for `METIS_DEV_SEED_FILE`, and gives every Metis run an unreachable D-Bus address so the real keyring is never touched. Then: notarize a task through the app path and verify the proof; check that the `submitted` hash is the one that landed; kill Metis right after the hand-over, check the row kept the hash and the orphaned sidecar exits, then `--resume` until it's confirmed through the indexer with the same transaction; and the errors: Notarize off (nothing started, no data dir), no contract (nothing stored), an address with no contract (`NO_CONTRACT` advice, row failed), no keyring, the dev seed file refused on Preview, and the seed in no output.
- **Results** (2026-11-19, local devnet, wallet A, machine heavily loaded): all 20 checks passed. App path from process start to confirmed row: 85 s, most of it the wallet syncing from scratch in a fresh data dir. Resume after the kill: confirmed on the first lookup (0.3 s). The orphaned sidecar exited 16 s after the kill, once its transaction was in. `e2e.mjs` (N2) still passes with the sidecar changes.
- **Manual check in the real UI** (headless sway, devnet, wallet A): Preferences → Accounts → Midnight showed the sidecar running, proof server, sync, address and balances; Notarize… from the task menu opened the dialog; confirming showed the toast and the status bar indicator, then "Notarized … (block 3655)"; the details tile showed the date, its menu exported the proof (into `backups/proofs/`, no portal in that session), and `metis verify-proof` said ✔ Valid. After editing the task the tile said "Changed since…". With the proof server URL pointed at a closed port, the menu entries were greyed out with "The proof server isn't running" and the page showed it in red. Ctrl+Q stopped the sidecar.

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
| App path (N3) | `e2e-app.mjs`: `metis notarize --task` with settings, seed file and process management | ✔ confirmed, proof valid; `submitted` hash = landed hash; kill + `--resume` confirms the same transaction; Notarize off, no contract, unknown contract, no keyring, dev seed file on Preview all refused with their message |
| Real UI (N3) | Headless sway, devnet, wallet A | ✔ Midnight page, dialog, toast, status bar, tile, export, "changed since", greyed-out entries when the proof server is down, Ctrl+Q stops the sidecar |
| Sidecar bundle (N3) | `npm run bundle`, copied to a directory without `node_modules`, devnet sidecar test | ✔ deploy, notarize, repeat, shutdown |

**Checked against source and docs only** (not executed): no Rust end-user SDK; local-only proof server `9.0.2` and its RAM needs; Preprod/mainnet need Blockfrost; circuits can only compare block time. (The headless `WalletFacade` and the DUST flow are now executed, above.)

**Not tested yet:**
- Anything on Preview (N4): deploy, sync time on a long chain, the faucet, fees.
- The race where another copy of a commitment lands first and ours fails on-chain. The sidecar maps it to `alreadyNotarized` (unit-tested with a mock), but the fee and the exact error weren't observed.
- Whether the test-token faucet can be called by a script.
- `NOT_SYNCED`, `NO_DUST`, `NO_FUNDS` and `NETWORK` against real failures (unit-tested with a mock backend only).
- The sidecar on Windows and macOS, and the bundle on them.
- The real OS keyring path (`keyring` with Secret Service): only the "no keyring" error was exercised; a working keyring wasn't, to keep the developer's keyring untouched. The in-memory store covers the logic.
- Export Proof's file dialog (the headless session had no portal, so the fallback into `backups/proofs/` ran), Get Test Funds' faucet page, Register for DUST and Restore From Phrase in the UI (the devnet wallet was already funded and registered), and the lower part of the Midnight page (list, Advanced), which the headless session couldn't scroll to.
- Preprod (Blockfrost URLs for the node and the indexer's WebSocket are guesses).
- Packaging: the AppImage and the Windows build don't include Node or the sidecar yet.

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
9. **Rootless Docker and the proof server's downloads.** On the development machine (rootless Docker), containers on the compose network lost outbound DNS and HTTPS for a while, so the proof server couldn't fetch its parameters and exited or hung. The parameters had to be fetched on the host and copied in. Users may hit the same. N3 names it in the `PROOF_SERVER_DOWN` and timeout messages, and the README shows how to fill the cache.

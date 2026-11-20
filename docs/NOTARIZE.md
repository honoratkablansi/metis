# Notarize on Midnight: Design

> Opt-in. Prove that a task or project existed in a given form by a given time,
> without publishing its content.

Status: **released in v0.1.6** (2026-11-20). Option B (pure Rust, §12) was chosen (§11.1, §13). Phases N0–N1 (offline and on-chain verification) and B1–B5 (in-process wallet, prover, DUST registration, deploy, persisted state) are merged, and B3 notarized on the Preview test network. Notarize is off by default. The Node sidecar (option A, N2–N3) stays as a developer option and reference. What it adds is listed under v0.1.6 in [CHANGELOG.md](../CHANGELOG.md).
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

Since B1 the app talks to one interface, `Notary` in `src/notarize.rs`. Two backends sit behind it. The dialog, the Midnight page, the status bar and `metis notarize --task|--project|--resume` don't know which one runs.

```
Metis (Rust, one process)
┌──────────────────────────────────────────────────────────────┐
│ notarize_ui.rs, cli.rs ──► notarize.rs: Notary (backend boundary), records, resume
│                              │                         │
│                              ▼ default                 ▼ developer option
│   notarize_native.rs ─► native/ (keys, DUST,     SidecarNotary ─► Node sidecar + proof server
│                         proving, submit)          (option A, below)
│ notary.rs: snapshot, salt, commitment, SQLite records, proof export/verify
│ indexer.rs: GraphQL lookups (verify-proof, resume)
└──────────────────┬──────────────────────────────┬───────────────────────────┘
                   │ HTTPS / WSS                   │ HTTP(S) JSON-RPC
                   ▼                               ▼
              indexer (GraphQL, DUST events)      node (author_submitExtrinsic)
```

- **The boundary.** `Notary` has the same calls for both backends: `status`, `funding_info`, `register_dust`, `notarize`, `seed`, `replace_seed`, `phase`, `retry_now`, `shutdown`. Every call blocks, so the UI runs them on GPUI's background executor and the CLI on a thread. While a notarization runs, the backend sends `Event`s: `Progress {commitment, step}` (syncing, proving, submitted, included) and `Submitted {commitment, txHash}`. The UI and the CLI record the hash as soon as `Submitted` arrives, so the row is `submitted` before the block (crash-resume, §5). The records, the resume plan and the lookups through the indexer are shared code, as in N3.
- **Choosing the backend.** Native is the default in builds with the cargo feature `native`, which is now a default feature. `METIS_NOTARIZE_BACKEND=sidecar` (or `"backend": "sidecar"` under `notarize` in settings.json) picks the sidecar. The variable wins over the setting. There's no UI for it: it's a developer option. A build with `--no-default-features` has only the sidecar; asking it for native gives a clear error.
- **Native backend** (`src/notarize_native.rs` over `src/native/`, §12). The seed comes from the seed store below (the keyring, or `METIS_DEV_SEED_FILE` on `undeployed`). The wallet keys are derived from it once and kept in memory; the seed isn't. The DUST state is synced from the indexer on each status check and before each notarization. The first sync replays every DUST event of the chain; later ones read only the events since (the `dustLedgerEvents(id:)` offset). One notarization runs at a time, because each one spends DUST. Since B2 it also follows the wallet's NIGHT (the indexer's `unshieldedTransactions` subscription, resumed from the last transaction id) and registers it for DUST. A registration runs one at a time with notarizations.
- **Native errors** map to the same kind of sentences as the sidecar's codes: `NO_DUST` (not enough DUST; how to get some), `NO_CONTRACT` (the indexer knows no contract at that address), `WRONG_CONTRACT` (not a notary, or its `notarize` verifier key isn't the one compiled into Metis), `NETWORK` (indexer or node unreachable), `PARAMS` (the ZK parameters can't be downloaded or are damaged; says where they go), `TX_REJECTED` (the node refused it), `TX_FAILED` (in a block, but not a success), and "already notarized" as an answer, not an error. For Register for DUST (B2): `NO_FUNDS` (no tNIGHT to register), `DUST_NOT_YET` (the NIGHT hasn't made its own fee yet; says how many minutes to wait), `NIGHT_TOO_SMALL` (the NIGHT can never make its fee; send more), and "already registered" as an answer (0 outputs registered, nothing sent).
- **ZK parameters (native).** The DUST spend keys and the public parameters live in Midnight's parameter cache: `$MIDNIGHT_PP`, else `$XDG_CACHE_HOME/midnight/zk-params`, else `~/.cache/midnight/zk-params`. The notary circuit's keys are compiled into Metis. With an empty cache, the first notarization downloads what it needs from `https://srs.midnight.network/` (about 33 MB, checked against hashes pinned in the ledger crates), then proves. Metis fetches the DUST keys before proving starts, so a download problem shows as `PARAMS` with the folder in the message, and nothing is sent. Later runs read the cache. `MIDNIGHT_PARAM_SOURCE` changes the download URL (the e2e test points it at a closed port).

### Option A: the sidecar backend (developer option)

**What the sidecar is still for (since B4).** Metis deploys, registers for DUST and notarizes in Rust, so neither users nor developers need Node or a proof server. The sidecar stays as the reference implementation on Midnight's supported TypeScript SDK: when a Rust result looks wrong, it's the second opinion (B4 checked that it notarizes against a contract Metis deployed in Rust). It's also a fallback backend (`METIS_NOTARIZE_BACKEND=sidecar`) if a network upgrade breaks the Rust path before Metis catches up. Its code and tests (`e2e.mjs`, `e2e-app.mjs`) are kept.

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

**Why a sidecar first ✔:** there is no Rust end-user SDK. The official crates (`midnight-ledger`, `midnight-zkir`…) are low-level, with no wallet sync, DUST handling or transaction balancing. The supported path is TypeScript: `@midnight-ntwrk/midnight-js-*` 5.0.1, `wallet-sdk-facade` 5.0.1, `compact-runtime` 0.21.0, `ledger-v9` 1.0.2. A headless Node wallet from a seed is the documented pattern (`WalletFacade.init`, `MidnightWalletProvider.withWallet`). `midnight-node-toolkit` (Rust) exists but is described as not a production end-user wallet.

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
- **Proof server** ✔: `midnightntwrk/proof-server:9.0.2`, local only (there's no hosted prover; Midnight advises against remote proving). About 1.5 GiB RAM. Metis checks `GET :6300/health` and explains how to start it if it isn't running.
  - On first use it downloads public parameters from `srs.midnight.network` (tens of MB, verified against hashes) into `MIDNIGHT_PP=/var/cache/midnight/zk-params`. Mount a volume there to keep them. Each circuit size needs its own file, fetched on first use: the notary circuit needs `bls_midnight_2p8`, so the first notarization can wait on a download. Without network access the request hangs for minutes, then fails.

### Shared by both backends

- **Verification is pure Rust** ✔ (N1, `src/indexer.rs`): query the indexer's GraphQL (`contractAction(address, offset: {transactionOffset: {hash}})` → `transaction { hash block { height timestamp } }`, plus the contract `state` to check membership). It needs no Node, wallet or Docker, so anyone with Metis (or `curl`) can verify. Note: `Block.timestamp` is documented as a UNIX timestamp, but the live value is in **milliseconds**.
  - `state` is the contract's state at the **end of the action's block** (indexer source). So membership means "existed no later than the end of block B".
  - The state is decoded with Midnight's own crates (`midnight-onchain-state` and friends). A byte search would be wrong: keys are stored with trailing zero bytes stripped.
  - **Trust:** verification relies on the indexer. Metis checks that its answer is about the right contract and transaction, but can't check that the indexer reports the chain honestly. Ask another indexer (`--indexer`) to cross-check.
- **Network** ✔: default `preview` (`rpc.preview.midnight.network`, `indexer.preview.midnight.network/api/v4/graphql`). `preprod` needs a Blockfrost project token (a setting). `undeployed` (local devnet) is used for development and tests. Mainnet is out of scope for v1; what it would take is in [MAINNET.md](MAINNET.md).
- **Seed custody** (built in N3, `src/seed.rs`): 32 random bytes, generated on first start, stored in the OS keyring (`keyring` 4.2, its `v1` stores: Secret Service over zbus on Linux, Keychain, Credential Manager) as hex, service `dev.metis.Metis`, account `midnight-wallet-seed`. It's read back after saving, so a keyring that drops writes is caught before anyone funds the address. The native backend derives the wallet keys from it in-process and keeps only the keys; the sidecar gets it in `init` over stdin only. It never goes to disk in plain text, argv, the environment or a log. The recovery phrase is the 24-word BIP-39 encoding of those bytes (`bip39` crate). It restores the wallet in Metis (Preferences → Restore From Phrase); it is not a Lace phrase, because Lace derives its seed from the words with BIP-39's PBKDF2 step.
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

## 7. UI (built in N3, backend-neutral since B1)

The UI is the same for both backends (§4). With the native backend (the default) a few rows differ: no proof server row and no proof server field. Since B2 both show the tNIGHT balance and **Register for DUST** works with both. Notarization rows and the status bar show the native steps.

- **Preferences → Accounts → Midnight** (`src/notarize_ui.rs`):
  - Notarize switch (off by default) and the network (Preview, Preprod, Local devnet).
  - Status: the engine. Native: "Notarize engine · Built in: proves on this computer, no proof server needed", Starting… or Ready, or stopped after an error (no keyring…) with the reason and **Try Again**. Sidecar: running, starting, restarting in N s, stopped after an error, with the reason and **Try Again**. Then the proof server (sidecar only), sync, address (copy button), balances (tNIGHT and DUST), **Refresh**. Refreshed every 20 s while on; with native each refresh reads only the new NIGHT transactions and DUST events.
  - Wallet: **Get Test Funds** (copies the address, opens the faucet; on a devnet it says to send tNIGHT yourself), **Register for DUST** (enabled while some NIGHT doesn't generate DUST; the line under it says how many outputs. Too early after funding, it says how many minutes to wait), **Recovery Phrase** (a warning, then the 24 words and Copy), **Restore From Phrase**.
  - Notarizations, newest first (50 at most): title, network, status or date and block, **Export Proof…** for confirmed ones, **Retry** for failed ones. A row being sent shows its step with native: "Syncing the wallet…", "Proving…", "Submitted, waiting for a block…", "In a block, confirming…" (the sidecar shows "Sending…").
  - Advanced, per network: contract address, node and indexer URLs, the proof server URL (sidecar only; kept in the settings either way), Blockfrost token (Preprod). Empty means the built-in default.
- **Notarize…** in the task menu (the row's ⋮ and the details panel's ⋮) and **Notarize Project…** in a project's ⋮ menu. Hidden while Notarize is off; greyed out with the reason when it's not ready (no contract, proof server down, syncing, no tNIGHT and no DUST, no DUST, a backend error; native has no proof server). The dialog says what gets frozen (title, description, dates, priority, labels, number of sub-tasks and attachment names; for a project, its sections and tasks), that only a fingerprint is published and what is public, that it usually takes under a minute plus a DUST fee (native: "Proving on this computer"), and mentions an earlier notarization. Its Notarize button is disabled with the reason when not ready, next to a button to the Midnight page.
- **List rows and board cards:** a notarized task is marked at first sight. A violet **Notarized** chip with a stamp icon (`theme::notarized_color`, a colour no view, project or label uses) sits right after the title in list view, so it's the last chip to clip in a narrow window. On a board card it's the first pill, and the card's border takes the same colour. While a notarization is pending or sent, a grey **Notarizing…** chip shows instead. Failed attempts show nothing. Driven by `Workspace::notarized_mark`.
- **Details panel:** a **Notarized** tile (next to Deadline): the latest confirmed date and block, "Changed since …" in front when the task now differs from that snapshot (`taken_at` aside), "Pending…", the failure, or "Not notarized". Its menu has **Export Proof…** per confirmed notarization, **Notarize…** and **All Notarizations**. Shown when Notarize is on or the task has notarizations.
- **Export Proof…** asks where to save `<title>.metis-proof.json` (starting in Documents). Without a file dialog (no desktop portal) it saves into `<backups>/proofs/` and says where.
- **Status bar:** "Notarizing…" (or "Notarizing N…") while a row is pending, submitted or being sent; it opens the Midnight page. Its tooltip is the current step with native.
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
| **B1** ✅ | The app's Notarize on the native backend (§4, §12): backend boundary, native as the default build and backend, keyring seed, progress events, native error sentences, status without a proof server; sidecar kept as a developer option | local devnet |
| **B2** ✅ | NIGHT balance, DUST registration and a NIGHT transfer in the native wallet: a fresh wallet goes from test funds to a notarization without the sidecar | local devnet |
| **B4** ✅ | Deploy the notary contract in Rust (immutable: no maintenance authority); the e2e tests deploy with it, so no Node is needed anywhere | local devnet |
| **B5** ✅ | Wallet state kept between runs, DUST spent by transactions in flight tracked across processes, a drift guard for the hand-written program, a node runtime guard, the "landed first" race; Preview read-only measurements (B3 groundwork) | local devnet, Preview read-only |
| **B3** ✅ | Preview end to end with the built-in wallet: the DUST history across Preview's ledger-8 → 9 fork, submission over the node's WebSocket, a shared Preview notary deployed and built in as the default, notarizations verified against Preview's indexer | Preview |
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
- **Process management** (`src/notarize.rs`, `Notary`; since B1 `SidecarNotary`, behind the boundary): one per configuration; a settings change replaces it. The sidecar starts on the first call (in practice the first status check, right after enabling): checks Node, loads or makes the seed, spawns `node main.js` with stderr captured into the log (and its last 40 lines kept for errors), sends `init`. Calls may overlap: `src/sidecar.rs` now has a reader thread that hands each answer to its call by id and passes notifications on. A failed start or a crash waits 2 s, then 4 s, 8 s… up to 5 minutes before the next attempt; errors a retry can't fix (no Node, no sidecar, no keyring, bad settings, `INVALID_PARAMS`) stop it until the user changes something or presses Try Again. Method time limits: `init` 5 min, `notarize` and `registerDust` 20 min, others 60 s. On quit the app asks the sidecar to stop (3 s, then kill); if Metis dies, the sidecar sees its stdin close, finishes what's in flight and exits.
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

**What B1 does, in detail:**
- **Default build.** `native` is a default cargo feature. `cargo build` and the release workflow build it; `--no-default-features` builds without it (sidecar only). Both feature sets pass fmt, clippy and tests. The release binary grows by about 32 MB (§12). The notary circuit's keys are compiled in; the ZK parameters are downloaded on first use, not bundled.
- **Backend boundary** (`src/notarize.rs`). `Notary` wraps either the native backend (`src/notarize_native.rs`) or the sidecar (`SidecarNotary`, the N3 code unchanged). `NotaryConfig` names the backend; the sidecar's Node and `main.js` are only looked for when the sidecar is chosen, so a missing sidecar doesn't matter to native. Settings key `notarize.backend` (`native` or `sidecar`, absent by default) and `METIS_NOTARIZE_BACKEND` choose (§4).
- **Native backend.** Seed from the seed store, never from a dev-config file (`--native --dev-config` stays for tests). Keys derived once per backend instance. `status` syncs and answers the address, synced, and the DUST balance; NIGHT is `None` and there's no proof server field. `funding_info` gives the address and the faucet page. `register_dust` answers `NOT_YET`. `notarize` serializes calls, syncs (incremental after the first time), checks the contract, builds, fetches the DUST keys if needed, proves, submits, sends `Submitted` with the hash, waits for the block. A permanent seed problem (no keyring, dev seed file on Preview) stops it until Try Again, like the sidecar.
- **Native engine changes** (`src/native/`). Typed failures (`native::Failure`) on the errors a user can act on, found behind any `anyhow` context. A `Wallet` that keeps the DUST state between syncs and reads `dustLedgerEvents(id: <last>)`. Progress steps. `wss://` subscriptions through `tungstenite`'s rustls feature (with the OS roots), so Preview's indexer works. The indexer's WebSocket URL can be given (Blockfrost). URLs in messages drop their query (a token may be there).
- **The UI** (§7) and **`metis notarize`** use only the boundary. The CLI prints the steps and `submitted: transaction <hash>`, and names the backend on the wallet line.
- **Tests:** unit tests for the backend choice (setting, variable, a build without native), native error sentences and codes, readiness without a proof server or NIGHT, the native backend without a network (no keyring is permanent; network down gives `NETWORK` and the address is still known; refusals before any call; syncing is the first event), failures behind context, the settings key; an ignored live test reads the tip over HTTPS and a DUST event over `wss://` from Preview's indexer.
- **Running the app's native end-to-end test:**
  ```sh
  nix-shell --run 'WALLETS=/path/to/wallets.json WALLET=B node midnight/devnet/e2e-app-native.mjs'
  ```
  `midnight/devnet/e2e-app-native.mjs` builds `metis` with the default features (or uses `METIS_BIN`) and takes `CONTRACT`, or deploys one (with the sidecar in B1; in Rust through `metis notarize --deploy` since B4). Each run gets a throwaway `settings.json` with the proof server URL on a closed port and `node_path` set to a missing file, a 0600 seed file for `METIS_DEV_SEED_FILE`, and an unreachable D-Bus address. It checks: the native backend ran, with progress; the row is confirmed and the `submitted` hash is the one that landed; `verify-proof` says ✔ Valid; a kill right after `submitted` leaves the row `submitted` with its hash, and `--resume` confirms the same transaction with no second one; Notarize off, no contract, an address with no contract (`NO_CONTRACT` advice, row failed), no keyring and the dev seed file on Preview are refused; ZK parameters that can't be downloaded (empty `MIDNIGHT_PP`, `MIDNIGHT_PARAM_SOURCE` on a closed port) give the `PARAMS` sentence with the folder, and the row fails with nothing sent; the seed appears in no output.
- **Results** (2026-11-20, local devnet, wallet B, contract `3bd3ef665567bd7791ff4d5c97aba577d765571fcab1259a12f1f7735ef898ad`, debug build, warm parameter cache): all 27 checks passed in 57.6 s. App path from process start to confirmed row: 28.0 s. Resume after the kill: confirmed on the 4th `--resume` (15.3 s, waiting for the block). Parameter refusal: 1.0 s. `e2e-native.mjs` still passes (26.3 s: sync 0.8 s, build 0.2 s, prove 7.7 s, submit 0.1 s, inclusion 17.4 s). `e2e-app.mjs` with `METIS_NOTARIZE_BACKEND=sidecar` and wallet B passes all 20 checks (101 s): the sidecar still works as a developer option.
- **Real UI** (headless sway + grim + lavapipe, devnet, wallet B through the dev seed file, proof server URL on a closed port, Node path missing): the Midnight page shows "Notarize engine · Ready", synced, the address and the DUST balance (it refreshed by itself), no proof server row, "Not Yet" for Register for DUST, no proof server field under Advanced. Notarize… from the task menu: the dialog says "Proving on this computer", the status bar shows "Notarizing…" with the step as tooltip, the row shows "Proving…" then "Submitted, waiting for a block…", then the date and block (5690 and 5717 for two tasks).

**What B2 does, in detail:**
- **NIGHT tracking** (`src/native/night.rs`). The indexer has no "UTXOs of an address" query. Metis subscribes to `unshieldedTransactions(address, transactionId)`, the same subscription the TS wallet SDK uses. Its first message is a progress note with the highest transaction id the indexer has for the address. Then come the transactions, each with the outputs it created and spent. Metis applies them in order to a set of unspent NIGHT outputs (`tokenType` all zeros, owner the wallet's address) and stops once the highest id has arrived. The next sync starts after the last id applied (the argument is inclusive). A fresh address answers with a highest id of 0. Each output keeps its value, intent hash, output index, `ctime` and `registeredForDustGeneration`. The balance is the sum of the unspent outputs. Each app session or CLI run reads the address's transactions once, then only new ones.
- **Status.** The native `status` answers the tNIGHT balance and how many outputs don't generate DUST yet. The Midnight page, `metis notarize --task` and `--register-dust` show them. A wallet with no tNIGHT but some DUST left can still notarize.
- **Register for DUST** (`native::register_synced`, recipe from midnight-node's toolkit, `register_dust_address.rs`):
  1. Plan: every unregistered NIGHT output is registered. The one with the most retroactive DUST pays the fee and goes alone in the guaranteed offer. The others go in the fallible offer. Each comes back to the wallet with the same value (one output for the guaranteed input, one combined output for the fallible ones). Inputs and outputs are sorted.
  2. One `DustRegistration` of the wallet's NIGHT key to its own DUST key, with `allow_fee_payment` set to the paying output's retroactive DUST at the tip's time: `min(value × generation_decay_rate × (now − ctime), value × night_dust_ratio)`, the ledger's `generationless_fee_availability`. Metis claims 5 seconds' worth less, in case the indexer's `ctime` and the ledger's differ. Claiming less loses nothing: what the fee doesn't use seeds the new DUST output. The `DustActions` `ctime` is the tip's time.
  3. Fee: the ledger credits `allow_fee_payment` as DUST to the fee balance. If that covers the fee (with the usual 3-block margin), there's no DUST spend and no ZK proof at all. If not, and the wallet has DUST, DUST spends make up the rest. If neither covers it, Metis answers `DUST_NOT_YET` with the wait: the seconds until the paying output has generated the fee, at `value × generation_decay_rate` SPECK per second, rounded up to minutes. If even its cap is below the fee: `NIGHT_TOO_SMALL`.
  4. Signing comes last. `pay_fees` takes a signer and calls it on every fee-paid candidate, so the signatures cover the final DUST actions. A fee retry after proving builds a new candidate from the unsigned transaction and signs it again. Signing uses the ledger's `Intent::sign`: one Schnorr signature per NIGHT input (guaranteed and fallible) and one for the registration, all over the intent's `data_to_sign(1)`. Metis refuses to sign an intent twice.
  5. Prove (nothing to prove without DUST spends: it only converts markers), seal, submit, wait for the block, as for a notarization. The DUST spend keys are fetched only when there are DUST spends.
  - Nothing to register: no NIGHT gives `NO_FUNDS`; all NIGHT already generating gives "already registered" (`register_dust` answers 0, nothing is sent).
- **NIGHT transfer** (`native::transfer_synced`, development only): picks the largest outputs until the amount is covered, sends the amount and the change back to the wallet, pays the fee with DUST, signs last. Inputs plus outputs up to 3 go in the guaranteed offer, more in the fallible one (the toolkit's `MAX_GUARANTEED_INPUTS_OUTPUTS`). NIGHT received by an address that is registered generates DUST at once (seen on the devnet: the funder's change and the returned NIGHT were registered without a new registration).
- **Commands.**
  - `metis notarize --register-dust`: the Midnight page's button, with the app's settings and seed store. Prints the wallet line, then `✔ registered N NIGHT output(s)…`. Already registered: `✘ Nothing to register…`, exit 1. Too early: the `DUST_NOT_YET` sentence, exit 1.
  - `metis notarize --native --dev-config <file> --register-dust`: the same from a dev config, with the steps, timings and the claimed amount.
  - `metis notarize --native --dev-config <file> --transfer <tNIGHT> --to <address>`: sends tNIGHT (up to 6 decimals). The address must be of the dev config's network.
  - `--native --wallet` now prints a `NIGHT` line: STAR, tNIGHT, outputs, and how many aren't registered.
- **Tests:** unit tests for the NIGHT set from the devnet's own subscription messages for wallet B (progress, the funding transfer, the registration), resuming and repeats, other tokens and owners, the end of the stream, the retroactive DUST formula and its cap, the registration plan (no NIGHT, all registered, which output pays), the wait, input selection, address parsing, the registration intent's shape (offers, sorting, one output back per offer, the claim, no signatures yet, balance), signing order (a signature made before the DUST actions change no longer verifies; `pay_fees` signs each candidate after paying; an intent is signed once), the transfer's shape (change or none, guaranteed or fallible), tNIGHT amounts, and the new error codes and sentences.
- **Running the end-to-end test:**
  ```sh
  nix-shell --run 'WALLETS=/path/to/wallets.json WALLET=B node midnight/devnet/e2e-dust-native.mjs'
  ```
  `midnight/devnet/e2e-dust-native.mjs` builds `metis` (or uses `METIS_BIN`) and uses `CONTRACT` (in B2 the default was the notary wallet B deployed, `3bd3…98ad`; since B4 the funder deploys a fresh one in Rust). It makes a fresh wallet from a random seed and checks: `--wallet` shows no NIGHT, and registering is refused ("no tNIGHT"); the funder (wallet B) sends it 2,000 tNIGHT with `--native --transfer` (`AMOUNT` changes it); the fresh wallet shows them, one output not registered; `metis notarize --register-dust` through the app path (settings, dev seed file, native backend) registers it, retrying every 10 s while it answers "Not yet… Try again in about N minutes"; registering twice is refused on the app path and on `--native`, and nothing is sent; once DUST reaches 5×10¹⁴ SPECK, `metis notarize --task` through the app path confirms and `verify-proof` says ✔ Valid; the fresh wallet sends the tNIGHT back to the funder with its own DUST; neither seed appears in any output. The proof server URL is a closed port and the Node path is missing, as in `e2e-app-native.mjs`.
- **Results** (2026-11-20, local devnet, funder wallet B, contract `3bd3ef665567bd7791ff4d5c97aba577d765571fcab1259a12f1f7735ef898ad`, debug build, warm parameter cache): all 22 checks passed in 153 s. Transfer from B: 26.4 s (proving the DUST spend 7.0 s, inclusion 17.4 s). Register for DUST: 41.3 s from the first try, with two "Not yet… Try again in about 1 minute." answers first. The registration transaction itself took 19 s (build 35 ms, prove 6 ms with no proof, 713 bytes, inclusion 18 s). Its fee was paid entirely from the NIGHT's own DUST: 203,260,687,983,723 SPECK by the indexer (232,588,188,865,432 with margin), against 413,350,000,000,000 claimable. DUST from 1.9×10¹⁴ to 5×10¹⁴ SPECK: 23.7 s. Notarize through the app path: 27.1 s, ✔ Valid. Sending the tNIGHT back: 23.6 s. `e2e-app-native.mjs` (24 checks, 69 s, with `CONTRACT`) and `e2e-native.mjs` (31 s) still pass.

**What B4 does, in detail:**
- **The deploy** (`tx::deploy`, `native::deploy_synced`, recipe from B-RESEARCH §B4 and midnight-node's toolkit): a `ContractDeploy` with a random nonce, alone in the segment-1 intent. Its `ContractState` is:
  - the notary's initial state, as the compiled constructor builds it: `[Map {}, Cell(0u64)]` (the `commitments` set and the `count` counter);
  - one operation, `notarize`, with the compiled-in ZKIR v3 verifier key (`ContractOperation::new(Some(vk), None)`, no IR, as midnight-js deploys);
  - an empty maintenance authority (below), no balance.
  The deploy needs no proof and nothing is signed. Its DUST fee goes through the shared pay → prove → check → submit → wait path. The address is the SHA-256 of the tagged deploy, so Metis prints it before submitting. After the block it waits until the indexer has a contract there, decodes it, and runs the same check as for any notary (a `notarize` entry point with the compiled-in verifier key).
- **Fee.** The ledger's estimate for an unproven deploy came out about 0.1% low on the devnet every time. That cost a second DUST proof (about 6 s). Deploys now pay 0.5% more DUST up front. Any fee retry after proving now adds what's missing (twice, as margin) to what was paid, instead of the whole fee again.
- **Maintenance authority: empty (decided).** The committee is empty, the threshold is 1 and the counter is 0 (`ContractMaintenanceAuthority::new()`). A maintenance update must carry at least `threshold` signatures, each from a committee member (`verify.rs`: `KeyNotInCommittee`, `ThresholdMissed`). With no members, no update can ever be valid. So nobody, including whoever deployed it, can replace the verifier key, add operations or change the authority. A notary's rules should never change, and anyone reading the state can see that they can't. The devnet node accepted it (every B4 deploy). The other option, one Schnorr key from the wallet with threshold 1 (like the JS SDK's fresh key), would let the deploying wallet change the circuit later; a reader would have to trust that it won't. The sidecar's deploys use a fresh key that is thrown away, which is immutable in practice but not provably.
- **Commands.**
  - `metis notarize --native --dev-config <file> --deploy`: deploys from the dev config's wallet (local devnet only, like every dev-config command). `contractAddress` is optional in the dev config now.
  - `metis notarize --deploy [--on-public-network]`: the app path. It deploys from the Notarize wallet and stores the address as the current network's `contract_address` in settings.json. On any network but the local devnet it's refused unless `--on-public-network` is given, before anything starts: a contract there is permanent, public and costs DUST, and N4 sets a shared one.
  - The boundary has `Notary::deploy(public)`, with the same refusal. The sidecar backend answers it with its own `deploy`, which it allows on `undeployed` only.
  - **Midnight page:** on the local devnet only, Advanced has **Deploy a Notary Contract**. It deploys, stores the address, refills the field and restarts Notarize with the new contract. There's no button on public networks.
- **e2e scripts deploy in Rust.** `e2e-native.mjs` (`--native --deploy`, and checks the announced address is the one the indexer confirms), `e2e-app-native.mjs` (the app path `--deploy`, checks settings.json got the address, and that Preview is refused without the flag) and `e2e-dust-native.mjs` (the funder deploys with `--native --deploy`). `CONTRACT` still skips the deploy. None of them needs Node packages or the proof server now.
- **Tests:** unit tests for the deploy's shape (one deploy action and nothing else, the initial state equals the notary state, the operation passes the notary check, one operation, empty authority, no balance), its address (SHA-256 of the tagged deploy; the same seed gives the same address, another nonce another one), that the initial state is the test helper's, the optional `contractAddress`, and the Preview refusal.
- **Results** (2026-11-20, local devnet, wallet B, debug build, warm parameter cache):
  - A Rust deploy takes 22–31 s from process start: build 50 ms, one DUST proof 7–8 s, inclusion 14–18 s. The transaction is 4,819 bytes. Fee: about 7.1×10¹⁴ SPECK by the indexer (8.1×10¹⁴ paid with margin and pad), about 3.7 times a notarization's.
  - `e2e-native.mjs`: ALL PASSED (60 s, deploy included). `e2e-app-native.mjs`: ALL PASSED, 27 checks (83 s). `e2e-dust-native.mjs`: ALL PASSED, 23 checks (176 s). Notarizations against freshly deployed contracts confirmed and `verify-proof` said ✔ Valid.
  - The sidecar against a Rust-deployed contract: `e2e-app.mjs` with `METIS_NOTARIZE_BACKEND=sidecar`, `WALLET=B` and `CONTRACT=ec91bf4b59ddf09367c14b6adafe5e8b3cf341160ff2f1c128d99fe1684973e4` passed all 20 checks (90 s). The TS SDK ran the circuit against that contract's state, proved with the proof server and the transaction landed, so it's an ordinary notary contract to the SDK.

**What B5 does, in detail:**
- **Wallet state kept between runs** (`src/native/persist.rs`). One file per network and wallet: `<data dir>/midnight/<network>/native-wallet-<id>.json`, where `<id>` is the start of the SHA-256 of the address. It holds the `DustLocalState` (tagged, base64), the id of the last DUST event applied, the unspent NIGHT and the last unshielded transaction id, and the "bookings" below. A sync loads it, resumes both subscriptions from the saved ids, and saves the result. Writes go to a temporary file, are synced, then renamed; the mode is 0600 on Unix.
  - **What it reveals.** No seed and no secret key. It does tie the wallet's DUST outputs (values, nonces, creation times) to its address and DUST public key, lists its NIGHT outputs, and names its transactions in flight. On-chain, DUST outputs aren't linkable to the address; this file links them. It's as private as the database next to it.
  - **Damaged or foreign files.** A file of another format version, network, address or DUST key, or one that doesn't decode, is ignored with a log line, and the next save replaces it. The wallet resyncs from the first event.
  - The CLI's `--native --dev-config` commands keep the same file (under `METIS_DATA_DIR`), so tests exercise it.
- **DUST spent by transactions in flight.** `DustLocalState::spend` marks what it spends as pending (`pending_until`, 3 hours). Metis used to drop that state. Now:
  - Each transaction runs under the wallet's lock (`native::locked`): an OS file lock (`File::lock` on `native-wallet-<id>.lock`) taken before the sync and held while it picks DUST, builds, proves and submits. Right after the node takes the transaction, Metis marks the spent outputs pending in the saved state, books them (`{tx_hash, ttl, [nullifier, output]…}`), saves, and releases the lock. Then it waits for the block. The in-process wallet mutex is only ever taken after the file lock, so a status check can't deadlock with a notarization.
  - Another process (or thread) then syncs from that file and doesn't see those outputs. If the free DUST is short only because some is booked, it waits for that transaction and tries again, for up to 3 minutes.
  - Each sync settles the bookings: a transaction the indexer reports as `FAILURE`, or one still unseen after its TTL, puts back only its outputs (those still in the state: an output whose spend was replayed stays gone). A landed one is dropped; the replayed spend removes its outputs.
  - Two Metis processes on the same wallet but different data dirs don't share the file, so they can still pick the same DUST. The second transaction then fails at the node, and nothing is booked for it.
- **Young contracts and concurrent calls (found while testing).** The ledger declares a call's gas from its cost at build time plus 20% of the net bytes written (`construct.rs`, `gas_heuristic`) and checks it when the call is applied. While the notary's `commitments` set has fewer than about 9 members, each insert writes more bytes than the last, so a call built before another notarization lands no longer fits. The node refuses it (`Custom error: 104`, a transcript error) before it lands, so no fee is paid. From about 9 members on, the cost per insert stops changing (unit test `concurrent_budget`, which recomputes the ledger's rule for 0–6 and 10–100 members). Metis now waits until the contract's state changes and builds the call again, twice at most. The shared Preview contract should get a few notarizations before it's announced (N4).
- **Drift guard** (unit test `program_matches_the_compiled_circuit`). It builds the notarize call with the hand-written Impact program through the ledger, takes the call's proof preimage, and runs `ProofPreimage::check` against the compiled `notarize.bzkir` (the same check the prover runs before proving), for three commitments. It needs no keys and no network. A program that counts by 2 instead of 1 fails it. So a change to `notary.compact` that isn't copied into `notarize_program` fails `cargo test`. The program stays hand-written: the onchain-runtime macros give the same ops with more code, and the test is what guards it.
- **Node runtime guard.** Before submitting, Metis reads `state_getRuntimeVersion` and requires `specName` `midnight` and `transactionVersion` 4 (the devnet node 2.1.101 and Preview, specVersion 2001100, both answer that). Anything else gives `NODE_CHANGED` ("The Midnight node runs a newer runtime than this version of Metis knows how to submit to… Nothing was sent. Update Metis."). Reading the pallet and call indices from the metadata would need `frame-metadata`, `parity-scale-codec` and `scale-info`: three new crates for a value that changes with the transaction version anyway. Not done; the guard covers it.
- **The race: the same commitment lands first.** Metis checks membership before building. If the same commitment lands from another transaction afterwards (the same row resent by two processes, say), ours either lands and fails (its fee is paid) or is refused by the node (no fee). In both cases Metis now looks through the contract's actions in the blocks since its sync (`contractAction(address, offset: {blockOffset: {height}})`) for the first state that holds the commitment, and answers with that transaction: the row is confirmed with it, and a proof from it is valid. The log says which happened: "the same commitment landed first, in transaction … (block …); the node refused ours, so no fee was paid", or "ours (…) failed on-chain and its fee was still paid (… SPECK)".
  - On the devnet only the refusal happens: with one node, the transaction pool checks the second call against the first one, which is still waiting there, and refuses it. A landed-and-failed loser needs two nodes whose pools don't see each other's transaction in time. It wasn't constructed. The code path is the same, with the fee taken from the indexer's report.
- **Preview (B3 groundwork).** The development commands accept a Preview or Preprod dev config with `--on-public-network` (refused without it, like deploy). Read-only measurements and the one registration the user asked for are under "Results".
- **Tests:** unit tests for the state file (round trip of the DUST state, NIGHT, ids and bookings, mode 0600, no temporary file left, other wallets, networks and versions, damaged JSON and damaged DUST state ignored, the lock is exclusive), the drift guard and its negative case, the gas rule behind the young-contract refusals, the runtime guard; ignored live tests `preview_runtime` and `preview_sync_timing`.
- **Running the concurrency end-to-end test:**
  ```sh
  nix-shell --run 'WALLETS=/path/to/wallets.json WALLET=B node midnight/devnet/e2e-concurrent-native.mjs'
  ```
  It deploys a fresh notary in Rust (or uses `CONTRACT`), then: two `metis notarize --task` processes on the same wallet and data dir at once, both confirmed with different transactions, both proofs valid; a notarization stored but not sent (its DUST keys made unreachable), set back to pending as Retry does, then sent by two `metis notarize --resume` processes at once: the row is confirmed with the one transaction that succeeded, and the other process says "landed first"; the state file is 0600 without the seed; the seed is in no output.
- **Results** (2026-11-20, local devnet, wallet B, debug build, warm parameter cache):
  - Resumed sync (`--native --wallet`, state file present): 0.23 s, against 1.39 s from scratch (174 DUST events). Wallet B's state file: 18–20 KB.
  - `e2e-concurrent-native.mjs`: ALL PASSED, 11 checks, 96–101 s (two runs). The two notarizations took 48 s together: the first 24 s; the second waited for the lock (8 s), was refused once on the young contract, waited for the first to land, and was rebuilt. The race: one transaction landed, the other process proved, was refused (no fee), found the winner and confirmed the row with it (24 s).
  - All native end-to-end tests pass with B5's binary: `e2e-native.mjs` (14 checks, 53 s), `e2e-app-native.mjs` (27 checks, 90 s), `e2e-dust-native.mjs` (23 checks, 180 s) and `e2e-concurrent-native.mjs` (11 checks, 101 s).
  - Preview, read-only, release build (ignored test `preview_sync_timing` with wallet P): the runtime guard passes (0.7–1.0 s over HTTPS). **A full DUST sync on Preview fails.** Preview's DUST history starts with 2,847 events written by ledger 8 (protocol version 1.0.0, tag `event[v9]`, ids 1–2875), followed by 53,655 ledger-9 events (protocol 2001100, `event[v14]`; max id 76,364 on 2026-11-20). `midnight-ledger-v9` can't decode the first kind, and the DUST trees can't be rebuilt from the second kind alone (insertions must be linear). Downloading all 56,502 events took 8.9 s (Node client) and about 10 s in Metis before the decode failed. So the persisted state's size on Preview and a resumed sync couldn't be measured. Metis now says so ("DUST event 1 is from an older ledger…") instead of a decode error. It keeps no DUST state, and anything that needs DUST fails with that sentence. A first DUST registration, which pays for itself, still works. Replaying the ledger-8 part needs `midnight-ledger-v8` and a state migration at the fork, as the TS wallet does (it has separate v1 and v2 DUST wallets). That's B3 work.
  - **Preview DUST registration (the only spending on Preview, asked by the user):** wallet P (`mn_addr_preview1f2spyz4…ylgr`, 10,000 tNIGHT in two 5,000 outputs, neither registered) through `--native --dev-config <file> --on-public-network --register-dust`, release build, temporary config deleted afterwards. It registered both outputs on the first try: transaction `62fc6d522c0f3ee6d7dff507581ba9f1cf3033a258eda2161001edc4703e141b`, block 188674, 906 bytes, no proof. The fee was 487,810,640,345,297 SPECK by the indexer (557,922,720,914,481 with margin), all from the NIGHT's own DUST (245,819,245,000,000,000 claimable). 26.1 s from process start: sync about 10 s (mostly the DUST download that then fails), submit 1.4 s, inclusion 15.4 s. Afterwards `--wallet` shows 0 unregistered outputs, and a second registration is refused. The DUST balance can't be shown (above).
- **Release build:** `cargo build --release` (default features, native included) took 11 min 49 s on the shared machine. The binary is 84.6 MB (62.4 MB stripped). `.github/workflows/release.yml` needs nothing new: no crate was added in B5 (`--locked` still holds); `File::lock` is in std since Rust 1.89 and works on Windows; aws-lc-rs (the process-wide rustls provider for `wss://`) builds with the cmake and clang the Linux job installs and with `AWS_LC_SYS_PREBUILT_NASM=1` on Windows; ureq passes ring explicitly. The job doesn't strip the binary; stripping would save about 22 MB. Not run in CI (§11.8).

**What B3 does, in detail:**
- **Preview's DUST history (the B5 blocker).** Preview started on ledger 8 and forked to ledger 9. Its indexer lists 2,847 ledger-8 DUST events first (ids 1–2875, protocol version 1000000, tag `event[v9]`), then the whole DUST history again as ledger-9 events (from id 2876, protocol version 2001100, tag `event[v14]`). How others handle it:
  - The TS wallet SDK (`@midnightntwrk/wallet-sdk-dust-wallet`, variants v1 for ledger 8 and v2 for ledger 9) doesn't translate the state. `makeCrossLedgerMigration` (v2 `Migration.js`) carries only the key, the network and the cursor: "The indexer replays the timeline after the hard fork, re-emitting the wallet's history as events of ledger-v9 version… Carrying it across as well would double-count what the replay is about to deliver". `findDustTimelineStart` (v2 `Sync.js`) finds the first event whose `protocolVersion` reaches the new version and starts an empty v2 state there.
  - The indexer has a `protocolVersion` per DUST event (the SDK reads it); there's no snapshot and no query that names the fork.
  - midnight-node's helpers weren't needed: the SDK's design answers the question.
  - **So Metis skips the leading ledger-8 events when it starts from nothing, and replays the rest into an empty ledger-9 state.** No `midnight-ledger-v8`, no new crate, no target growth. It's correct because the replayed part is a complete history: a fixture of Preview's events at the boundary (ids 1, 2873–2875 and 2876–2915) shows that the ledger-8 ones don't decode, that the ledger-9 ones replay into an empty state with the trees filling from index 0, and that starting partway into them fails (the trees must fill in order). On Preview, the wallet's DUST then matches the chain: its spends were accepted, and its balance grows as expected.
  - A ledger-8 event after ledger-9 ones, or in a resumed state, is still an error ("DUST event N is from an older ledger…").
- **The DUST state and the spends' time must match one block.** The ledger checks a DUST spend's proof against the tree roots it recorded at the end of the last block at or before the spend's `ctime` (`post_block_update`, `root_history`). Metis took the tip, then streamed the events; on Preview, where most blocks have DUST events, a block often arrived in between. The spend was then proven on a tree one block ahead of its `ctime`, and the node refused it ("Custom error: 170", invalid DUST spend proof). Seen once in the first Preview e2e run. Now the sync reads the tip again after the events and, if a block came in, reads the new events and checks again, until the tip holds still. The devnet never showed it: there, blocks rarely carry DUST events Metis didn't make.
- **Submission over the node's WebSocket.** Preview's RPC proxy answers HTTP 403 to request bodies above about 8 KB (measured: 8,082 bytes accepted, 9,082 refused). A deploy is 4.8 KB and a notarization 7.4 KB of transaction, twice that in hex, so both were refused, while the 0.9 KB DUST registration had passed. `author_submitExtrinsic` now goes over the node's WebSocket (`wss://rpc.preview.midnight.network`, or `ws://` on the devnet; the `http(s)://` form of a node URL is turned into it). It accepted 40 KB. The runtime version check stays on HTTPS (small).
- **The shared Preview notary (product decision to confirm).** Deployed by wallet P with `--native --deploy --on-public-network`: `ad996520e6e1fb551a544ecd373267aafbdd7407cdd1b68933bab1e132df57db`, block 189288, transaction `387ee7531e19199e38d918db6a45f210e1e3f45353f57d226fbedacd64aceb6b`, fee 1,086,964,114,285,715 SPECK by the indexer (1,243,796,905,399,032 with margin and pad), 26.6 s (debug build). It's immutable (empty maintenance authority, B4). It's now the **built-in default contract for Preview** (`notarize::PREVIEW_NOTARY`, `default_contract`): with an empty contract field (settings and Advanced), Metis uses it; a dev config without `contractAddress` on Preview does too. Preprod and the devnet have no default. Preview gets wiped now and then (it was relaunched on 2026-11-07); the default must change with it.
- **Defaults checked:** Preview node `wss://rpc.preview.midnight.network` (submission over WebSocket, runtime check over HTTPS), indexer `https://indexer.preview.midnight.network/api/v4/graphql` with WebSocket `wss://…/api/v4/graphql/ws`. All three worked in B3.
- **The dev form on Preview.** `--native --dev-config <file> --on-public-network` accepts `preview` and `preprod` (B5); without the flag it's refused. A test-only variable, `METIS_DEV_SEED_FILE_ON_PUBLIC_NETWORK=<network>`, lets the app path read `METIS_DEV_SEED_FILE` on that one public network, so the app path can be tested without the OS keyring. Unset (the default), the seed file stays refused off the devnet, as before.
- **Tests:** unit tests for the fork boundary (fixture `src/native/fixtures/preview-dust-events.json`, 25 KB of public Preview events), the Preview default contract (settings and dev config), the seed-file override (only the named public network, never mainnet), node WebSocket URLs.
- **Running the Preview end-to-end test** (opt-in; spends a little Preview DUST from the test wallet):
  ```sh
  nix-shell --run 'PREVIEW_WALLET=/path/to/preview-wallet.json METIS_BIN=target/release/metis COUNT=2 node midnight/devnet/e2e-preview-native.mjs'
  ```
  It deploys nothing (it uses the built-in contract, or `CONTRACT`). It checks: a Preview dev config is refused without `--on-public-network`; a full DUST sync from an empty data dir (timed, and the state file's size), then a resumed one, with DUST in the wallet; `COUNT` notarizations through the development path and one through the app path (settings with only `network: preview`, the seed through the test-only override); `metis verify-proof` against Preview's public indexer says ✔ Valid for each, and a tampered copy is invalid; without the override the seed file stays refused; the seed is in no output. Without `PREVIEW_WALLET` it skips.
- **Results** (2026-11-20, Preview, wallet P, release build, warm parameter cache):
  - Full DUST sync from nothing: 44.6–46.0 s (2,847 ledger-8 events skipped, about 54,300 ledger-9 events replayed). Saved state: 8.6–11 KB. Resumed sync: 2.3–2.9 s. DUST at the first sync: 524.8 DUST in 2 outputs, rising (528.3 seven blocks later, 646.8 an hour later).
  - Three notarizations through the development path (blocks 189377, 189381, 189385): 24.2–27.0 s each from process start (sync 3.1–3.7 s, prove 2.9–3.0 s, submit 1.2–1.7 s, inclusion 16.6–18.7 s). 7,423 bytes each. Fees by the indexer: 247,307,725,018,072, 322,798,628,571,429 and 258,478,400,000,000 SPECK. `verify-proof` against Preview's indexer: ✔ Valid for all three; a tampered copy is invalid.
  - `e2e-preview-native.mjs` with `COUNT=2`: ALL PASSED, 15 checks, 125 s. Two more through the development path (22.6 s, 23.4 s; blocks 189491, 189495) and one through the app path with the built-in defaults (29.0 s; block 189500), all ✔ Valid against Preview's indexer. An earlier run hit the "Custom error: 170" above, which led to the fix.
  - The contract now holds 8 notarizations, close to where concurrent calls stop being refused (B5).
  - Devnet: all four native end-to-end tests still pass (`e2e-native` 14 checks 55 s, `e2e-app-native` 27 checks 89 s, `e2e-dust-native` 23 checks 169 s, `e2e-concurrent-native` 11 checks 101 s).

Each phase ends with `cargo test`, clippy clean, and doc updates (DESIGN.md §1 non-goals, README "makes no network calls", which becomes "unless you enable Notarize").

## 10. Verification status (2026-11-20)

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
| App path, native backend (B1) | `e2e-app-native.mjs`: `metis notarize --task` with settings and the seed store, proof server URL on a closed port, Node path missing | ✔ confirmed, proof valid; `submitted` hash = landed hash; kill + `--resume` confirms the same transaction; off, no contract, unknown contract, no keyring, dev seed file on Preview and unreachable ZK parameters refused with their message; seed in no output |
| Sidecar as developer option (B1) | `e2e-app.mjs` with `METIS_NOTARIZE_BACKEND=sidecar`, wallet B | ✔ all 20 checks |
| Real UI, native (B1) | Headless sway, devnet, wallet B | ✔ Midnight page without a proof server, DUST balance, "Not Yet" for DUST registration, dialog, status bar step, row steps, two confirmed notarizations |
| NIGHT tracking (B2) | `--native --wallet` on wallet B and on fresh wallets, against the devnet indexer | ✔ balances and output counts match the transfers; a fresh address ends at once (highest id 0, also on Preview's indexer) |
| DUST registration, self-paid (B2) | `e2e-dust-native.mjs` and a manual run with a fresh wallet | ✔ fee paid from the NIGHT's own DUST, no proof; "Not yet" with the wait when too early; refused twice and with no NIGHT |
| NIGHT transfer (B2) | `--native --transfer` from wallet B and back | ✔ amount and change land; NIGHT received by a registered address generates DUST |
| Fresh wallet to notarization (B2) | `e2e-dust-native.mjs`: fund, register, wait, `metis notarize --task`, `verify-proof` | ✔ all 22 checks, no sidecar, no proof server |
| Rust deploy (B4) | `--native --deploy` and `metis notarize --deploy` on the devnet; the e2e scripts | ✔ empty maintenance authority accepted by the node; the address known before submitting is the one the indexer confirms; native notarizations against it valid |
| Sidecar against a Rust-deployed contract (B4) | `e2e-app.mjs` with `METIS_NOTARIZE_BACKEND=sidecar` and `CONTRACT` = a Rust deploy | ✔ all 20 checks |
| Wallet state kept (B5) | `--native --wallet` twice; unit round trip | ✔ resumed sync 0.23 s vs 1.39 s fresh on the devnet; damaged and foreign files resync |
| Concurrent notarizations, one wallet (B5) | `e2e-concurrent-native.mjs` | ✔ both land; the lock keeps them off each other's DUST; the young-contract refusal is rebuilt |
| The race (B5) | Same commitment resent by two `--resume` processes | ✔ one transaction; the other refused (no fee), finds the winner, row confirmed with it |
| Drift guard (B5) | `ProofPreimage::check` against `notarize.bzkir` in `cargo test` | ✔ passes; a wrong program fails |
| Preview DUST registration (B5) | Wallet P, `--native --on-public-network --register-dust` | ✔ block 188674, fee from the NIGHT's own DUST; both outputs registered |
| Preview DUST sync (B5) | `preview_sync_timing`, read-only | ✘ the first 2,847 DUST events are ledger 8's; ledger 9's crate can't replay them (fixed in B3) |
| Preview DUST sync (B3) | `--wallet` with wallet P from an empty data dir, then again | ✔ 44.6–46.0 s full (ledger-8 part skipped), 2.3–2.9 s resumed, 8.6–11 KB state; DUST accrues |
| Preview deploy (B3) | `--native --deploy --on-public-network`, wallet P | ✔ `ad996520…57db`, block 189288; now the built-in Preview default |
| Preview notarize and verify (B3) | 3 + 2 through the development path, 1 through the app path; `verify-proof` against Preview's indexer | ✔ all Valid; a tampered copy invalid |
| Node runtime guard (B5) | `state_getRuntimeVersion` on the devnet and Preview | ✔ `midnight`, transaction version 4 on both |
| `wss://` to Preview (B1) | Ignored test `preview_wss`: tip over HTTPS, one `dustLedgerEvents` message over `wss://` | ✔; Preview had 55,576 DUST events (11.6 MB, streamed in 6.9 s by a Node client) |

**Checked against source and docs only** (not executed): no Rust end-user SDK; local-only proof server `9.0.2` and its RAM needs; Preprod/mainnet need Blockfrost; circuits can only compare block time. (The headless `WalletFacade` and the DUST flow are now executed, above.)

**Not tested yet:**
- Anything on Preview (N4) beyond the DUST registration: deploy, notarize. Native DUST on Preview needs the ledger-8 events replayed first (B5 results).
- Native with an empty parameter cache and a working download (only the failing download was run; the developer cache was warm).
- The race where another copy of a commitment lands first and ours lands and fails on-chain (needs two nodes; on one node the pool refuses ours, which B5 ran). The sidecar maps it to `alreadyNotarized` (unit-tested with a mock).
- `NOT_SYNCED`, `NO_DUST`, `NO_FUNDS` and `NETWORK` against real failures (unit-tested with a mock backend only).
- The sidecar on Windows and macOS, and the bundle on them.
- The real OS keyring path (`keyring` with Secret Service): only the "no keyring" error was exercised; a working keyring wasn't, to keep the developer's keyring untouched. The in-memory store covers the logic.
- Export Proof's file dialog (the headless session had no portal, so the fallback into `backups/proofs/` ran), Get Test Funds' faucet page, Register for DUST (sidecar) and Restore From Phrase in the UI (the devnet wallet was already funded and registered). B2's Register for DUST button with native wasn't pressed in the real UI either: `metis notarize --register-dust` runs the same backend call (`Notary::register_dust`), and the e2e test runs that.
- Register for DUST paid partly with existing DUST (a wallet that has DUST and gets new, unregistered NIGHT): unit-tested shape only. On the devnet, NIGHT sent to a registered address generated DUST at once, so the case didn't come up.
- A registration with several unregistered outputs (the fallible offer): unit-tested shape only.
- A transfer with more than 3 inputs and outputs (the fallible offer): unit-tested shape only. B1 scrolled the Midnight page with a discrete-wheel virtual pointer, so the list and Advanced were checked with native.
- Preprod (Blockfrost URLs for the node and the indexer's WebSocket are guesses).
- Packaging: the AppImage and the Windows build don't include Node or the sidecar, and with native they don't need to. The Windows and macOS builds with `native` weren't tried.

---

## 11. Open questions

1. **✅ Decided 2026-11-20: continue with option B (pure Rust, §12).** No Docker and no Node on the user's machine. Option A stays as the reference. Since B4 it's no longer the devnet deploy tool: Metis deploys in Rust, so no Node is needed even for development (§4, "What the sidecar is still for"). Background: Notarizing needs a local proof server (Docker, about 1.5 GiB RAM) and a Node 22 runtime. Is that acceptable for a "light" app, given it's opt-in? The alternative is a Rust-native path on the low-level ledger crates (`midnight-ledger`, `midnight-zkir`), which means rebuilding wallet sync and DUST handling: more work, and unsupported. Option B (§12) now does this for the notarize call and works end to end on the local devnet.
2. **Snapshot scope:** should attachment file hashes be included in v1?
3. **Wallet per user vs per notarization** (linkability vs funding friction).
4. **✅ Faucet automation: not scriptable.** The Preview faucet sits behind a Cloudflare Turnstile captcha (`POST /api/drips` needs an `X-Captcha-Token`; testkit's dummy token is refused). The user opens the faucet page (Get Test Funds), or another wallet sends tNIGHT (`--native --transfer` in development).
5. **✅ Fee on a duplicate:** the usual case is caught before building, no fee (N2, native too). The race (the same commitment lands first, after the check) is handled since B5: Metis finds the transaction that landed and confirms the row with it. On one node the second transaction is refused by the pool, so no fee (run on the devnet). If it lands and fails instead (two nodes), its fee is paid and Metis says so; not constructed.
6. **⏳ Decision pending: User-Agent.** On 2026-11-19 the Preview indexer's load balancer answered HTTP 403 to any User-Agent containing "metis", in any case (`metis/0.1.0` → 403, `notary/0.1.0` → 200). For now Metis sends ureq's default (`ureq/<version>`). Options: keep it, pick another name, or report it to Midnight. B3 saw a related limit on the node: Preview's RPC proxy answers HTTP 403 to request bodies above about 8 KB, so Metis submits over the WebSocket. The User-Agent wasn't the cause there (the same User-Agent passed with a smaller body).
7. **Reply size.** Every check downloads the contract's whole state, which grows with each notarization. Replies are capped at 64 MB. Revisit before N4, for example by asking the indexer for less or by checking a Merkle-tree contract instead of a set. Since B5 the native notarize path reads it a few more times in a race (one state per block since the sync) and while waiting for a busy young contract to change. On Preview (B3), the shared notary's state with 8 commitments is 2,951 bytes (a 5,984-byte reply in 0.54 s). Most of it is the verifier key; each commitment adds tens of bytes (estimated, not measured per entry), so the 64 MB cap is far away for now.
8. **CI run with the Midnight crates (2026-11-20).** A manual run of `.github/workflows/release.yml` on `ce3a313` built both platforms: Ubuntu 22.04 in 27 min, Windows in 31 min (28 min of it the Rust release build). On Windows, `AWS_LC_SYS_PREBUILT_NASM=1` works, and the Inno Setup script compiles with no warnings. The setup is 13.8 MB, up from 8.4 MB in v0.1.5. Notarize first shipped in v0.1.6, whose release description is CHANGELOG.md's v0.1.6 section.
9. **Rootless Docker and the proof server's downloads.** On the development machine (rootless Docker), containers on the compose network lost outbound DNS and HTTPS for a while, so the proof server couldn't fetch its parameters and exited or hung. The parameters had to be fetched on the host and copied in. Users may hit the same. N3 names it in the `PROOF_SERVER_DOWN` and timeout messages, and the README shows how to fill the cache.

---

## 12. Option B: in-process Rust (no Node, no proof server)

Branch `feat/notarize-b-rust-native`. Status: **works end to end on the local devnet** (2026-11-19). Since B1 (2026-11-20, branch `feat/notarize-native`) it is the app's default Notarize backend (§4, §9 "What B1 does"). The text below describes the engine as built in the spike; B1's changes are listed at the end.

**What it is.** The whole notarization runs inside the `metis` process, in Rust, with Midnight's official crates. There's no sidecar, no Node, no proof server and no Docker on the notarize path. Code: `src/native/`, behind the cargo feature `native` (a default feature since B1).

- `keys.rs`: derives the wallet's keys from its 32-byte seed the way the TS wallet SDK does (`wallet-sdk-hd` 4.0.0, `WalletSeeds.fromMasterSeed`). It uses BIP32 over secp256k1 at `m/44'/2400'/0'/<role>/0`, with role 0 for NIGHT and role 2 for DUST. The NIGHT key is a Schnorr key made from the role seed. Its hash is the address, bech32m-encoded as `mn_addr_<network>1…`. The DUST key is `DustSecretKey::derive_secret_key`. midnight-node's toolkit uses the same paths (`ledger/helpers/unsafe/src/ledger_9/wallet/hd.rs`).
- `chain.rs`: indexer and node. It reads the tip (`block { height timestamp ledgerParameters }`) and the contract's current state (`contractAction(address) { state }`), and gets every DUST ledger event from the `dustLedgerEvents` subscription over WebSocket (`graphql-transport-ws`, the same source the wallet SDK's DUST wallet syncs from). It submits with the node's `author_submitExtrinsic`. The extrinsic is encoded by hand: an unsigned v4 extrinsic carrying `Midnight::send_mn_transaction` (pallet 5, call 0). Its bytes match what polkadot.js builds against the devnet node's metadata (unit test). It waits for inclusion by polling `transactions(offset: {hash})`.
- `tx.rs`: the transaction.
  - The call's Impact program is written out op for op, as the Compact 0.36.1 compiler emits it in `managed/notary/contract/index.js`: the `member` check that must answer false, the set insert and the counter increment.
  - `StandardTransaction::add_calls` partitions the transcript and builds the proof preimage.
  - DUST state: `DustLocalState::replay_events` over the indexer's events, then `process_ttls`.
  - Fee: `DustLocalState::spend` on the wallet's outputs, put in the call's intent as `DustActions`. The amount comes from `fees_with_margin(params, 3)` and `balance()` on the unproven transaction, the same loop as the toolkit's `pay_fees`. The ledger estimates proof sizes on unproven transactions, so proving happens once. The proven transaction is checked again, and gets more DUST and another proof if it falls short.
  - No NIGHT is spent and nothing is registered, so nothing is signed: the DUST spend is authorized by its proof.
- `prover.rs`: in-process proving, by `Transaction::prove` with a proving provider that picks the ZKIR version from each circuit's IR, as the proof server does (`proof-server/src/versioned_ir.rs`). The DUST spend circuit is ZKIR v2 (`midnight-zkir` 2.2.0). The notary circuit is ZKIR v3 (`midnight-zkir` 3.2.1), and its keys are compiled into the binary (prover key 224 KB). Before proving, Metis checks that the contract's on-chain verifier key equals the compiled-in one. The Zswap and DUST keys and the public parameters come from Midnight's parameter cache (`$MIDNIGHT_PP`, else `~/.cache/midnight/zk-params`). They are fetched from `srs.midnight.network` when missing and checked against the hashes pinned in the ledger crates.
- `metis notarize --task <id> | --project <id> --native --dev-config <file> [--out <file>]` stores the notarization, runs all of the above, records the transaction and exports the proof, like `--dev-sidecar`. `metis notarize --native --dev-config <file> --wallet` prints the address, the DUST public key and the DUST balance from the chain. The dev config is the same file as for `--dev-sidecar`: `networkId` (must be `undeployed`), `nodeUrl`, `indexerUrl`, `contractAddress`, `seed`. A build without the feature answers `--native` with a message saying how to build it.

**Crates** ✔ (crates.io, Apache-2.0, versions aligned with what N1 already locked): `midnight-ledger-v9` 1.0.2 (`proving`, no default features), `midnight-zkir` 3.2.1 and 2.2.0, `midnight-transient-crypto` 3.1.0, `midnight-onchain-runtime` 4.0.1, `midnight-zswap` 9.0.1, `midnight-coin-structure` 3.0.1, plus N1's `midnight-base-crypto` 1.1.1, `midnight-onchain-state` 4.0.1, `midnight-serialize` 1.2.1 and `midnight-storage` 3.1.0. Others: `bip32` 0.5.3 (the toolkit's version, k256 backend only), `bech32` 0.12.0, `tungstenite` 0.30.0 (plain `ws://` only), `tokio` 1.54.1 (a current-thread runtime to drive proving), `rand` 0.8.8. **No git dependencies.** midnight-node's helper crates (`midnight-node-ledger-helpers`, `midnight-ledger-unsafe-helpers`) aren't on crates.io, and they pull ledger 8, subxt and the whole node workspace. So they were read, not reused. About 1,250 lines (`src/native/` without tests, comments included) do the part of them a notarization needs.

**Reused vs written here.** Reused: key derivation primitives, transcript partitioning and proof preimages, DUST state replay and spends, fee and balance computation, proving, sealing and serialization: all from the ledger crates. Written here: the HD walk and address encoding (small), the notary's Impact program, the indexer and node clients (GraphQL, graphql-ws, SCALE extrinsic), the versioned proving provider and key resolver, and the fee loop.

**Running its end-to-end test:**
```sh
nix-shell --run 'WALLETS=/path/to/wallets.json WALLET=B node midnight/devnet/e2e-native.mjs'
```
`midnight/devnet/e2e-native.mjs` builds `metis` with `--features native` (or uses `METIS_BIN`). It takes the contract from `CONTRACT`, or deploys one (with the sidecar until B4, the only step that needed Node and the proof server; in Rust with `--native --deploy` since B4). Then it checks:
- `--wallet` shows the address that's in the wallets file, and DUST;
- `metis notarize --native` on a task in a throwaway `METIS_DATA_DIR` gives a confirmed row and a proof file;
- `metis verify-proof` says ✔ Valid with the real block, and the tampered, never-submitted and unknown-transaction proofs fail with exit code 1, as in `e2e.mjs`;
- the seed appears in no output.

**Results** ✔ (2026-11-19, wallet B, contract `3bd3ef665567bd7791ff4d5c97aba577d765571fcab1259a12f1f7735ef898ad` deployed by wallet B with the sidecar):
- Milestone 1: the derived address is wallet B's address in `wallets.json` (`mn_addr_undeployed1wt3gys…h2g4x`).
- Milestone 2: replaying the chain's DUST events (84 at the time) gives one DUST output. Its value matches the TS wallet SDK's balance read at nearly the same moment, to the last 9 digits. The rest of the difference is accrual between the two reading times (Metis values DUST at the tip block's time, the SDK at the wall clock).
- Milestones 3–5: three notarizations (blocks 3290, 3307, 3707). The last two are `e2e-native.mjs` runs, ALL PASSED, including `verify-proof` ✔ Valid and the three negative cases.

| Step (release build, warm parameter cache) | Time |
|---|---|
| Sync: tip, contract state, 95 DUST events replayed | 0.27 s |
| Build the call and size the DUST fee | 0.04 s |
| Prove both proofs (call + DUST spend) and seal | 3.8 s |
| Submit | 0.14 s |
| Submission to inclusion | 14.7 s |
| `metis notarize --native`, process start to recorded row | 19.0 s |
| `--wallet` (sync only) | 0.2 s |

A debug build proves in about 12 s. Compare with option A's 42 s (§9), most of it the Node wallet's 18 s sync. The transaction is 7,425 bytes. The fee, as the indexer reports it, was 192,252,156,253,274 SPECK. Metis paid 219,991,289,373,201: the margin of 3 blocks of price increase, the same as the toolkit.

**Build cost** (shared machine, under load from other builds, so times are rough): with `native`, 40 more packages in `Cargo.lock`. The first debug build of the new dependencies took about 12 minutes. A full release build with `native` took 38 minutes. The release binary is 80.2 MB with `native` and 48.5 MB without, so about 32 MB more. The default build doesn't compile any of these crates.

**Changed in B1:**
- Wired into the app behind the backend boundary (§4); `--native --dev-config` stays as a development command.
- `wss://` works (`tungstenite` with `rustls-tls-native-roots`, a process-wide `aws-lc-rs` provider; no new crates in `Cargo.lock`). Checked live against Preview's indexer (ignored test `preview_wss`).
- The DUST sync is incremental within a backend instance: `dustLedgerEvents(id: <last applied>)`, which starts at that id. Each app session (or CLI run) still replays every event once; on Preview that was 55,576 events (11.6 MB) on 2026-11-20. Saving the DUST state to disk would remove that.
- Typed failures for the errors users can act on (§4 "Native errors").
- The DUST spend keys are fetched before proving, so a download problem is reported before any work.
- Notarizations from one backend instance run one at a time. That removes the "two in one block pick the same DUST output" problem inside one Metis. Two Metis processes on one wallet can still collide.

**Changed in B3:** Preview's DUST history across the ledger-8 → 9 fork, a sync that keeps the DUST state and the spends' time on one block, submission over the node's WebSocket, and a built-in default notary for Preview (§9 "What B3 does").

**Changed in B4:** deploys the notary contract (§9 "What B4 does"): immutable, with the compiled-in circuit. Deploys pay a 0.5% pad, and a fee retry after proving adds only what's missing.

**Changed in B2:** NIGHT tracking, Register for DUST, a NIGHT transfer (§9 "What B2 does"). The fee code takes a signer called on every fee-paid candidate, so anything that spends NIGHT or registers is signed after its fee is paid. The send path (pay, prove, check, submit, wait) is shared by notarize, register and transfer.

**Limits and what's unverified:**
- On Preview it has registered, deployed and notarized (B3), all from the test wallet P. A Preview deploy needs `--on-public-network`.
- On Preview the DUST history's ledger-8 part is skipped (B3); a chain that forked again would need the same rule for its new boundary. Only one fork was seen.
- The first sync on Preview replays about 54,000 DUST events (45 s with a release build; a debug build is several times slower). Later syncs read only new events.
- Preview's built-in notary contract is fixed in the binary. When Preview is wiped, Metis needs a new default (and a release).
- The deploy's 0.5% fee pad is tuned on the devnet only.
- The deployed state matches the compiled constructor's as far as the ledger and the SDK can tell (the notary check passes; the sidecar notarized against it). It wasn't compared byte for byte with a sidecar deploy's initial state, which differs anyway in its maintenance authority. The first sync there replays 55,576 DUST events; how long that takes in Rust wasn't measured.
- Since B2 the wallet follows its NIGHT, registers it for DUST and can send it (development command). Since B5 the NIGHT and DUST state are kept between runs (§9 "What B5 does"); the file is reread on every sync, so another process's changes are seen.
- "Already notarized" is answered from the contract state before anything is built. A race where the same commitment lands first afterwards is found and answered with the winning transaction (B5); the case where ours lands and fails (fee paid) needs two nodes and wasn't run.
- The Impact program is copied from the compiled contract. If `notary.compact` changes, the program must change with it. Since B5 `cargo test` catches a mismatch (drift guard). Proving also catches one (the circuit checks the transcript), and Metis refuses a contract whose verifier key isn't the compiled-in one.
- The extrinsic's pallet and call indices (5, 0) are fixed. Since B5 Metis refuses a node whose runtime isn't `midnight` with transaction version 4 (`NODE_CHANGED`) instead of sending a wrong extrinsic. They aren't read from metadata.
- On a young contract (fewer than about 9 notarizations), two notarizations built on the same state can't both land; the second is refused (no fee) and rebuilt, twice at most. Three or more at once may still fail one.
- The first notarization on a machine with an empty parameter cache downloads about 33 MB of keys and parameters. That was not timed: the cache was warm.
- The DUST UTXO selection is the toolkit's simple one: first outputs first. Since B5, DUST spent by transactions in flight is booked in the state file under a file lock, so processes sharing a data dir don't pick the same output. Processes with different data dirs on one wallet still can., and then the second fails at the node.
- Windows and macOS builds with `native` weren't tried.

---

## 13. Option branches (2026-11-19)

Five ways to notarize were built and tested, each on its own branch, on the local devnet (`undeployed`), each with its own funded test wallet. Option A is the main line. B to E are kept for later, when the Midnight network and its tools change. Each branch's own `docs/NOTARIZE.md` has a section with how to run its e2e test, timings, limits and what's unverified.

All are pushed to `origin`. N0 and N1 (`feat/notarize-n0`) are shared by all five.

| Option | Branch | Commits | Notarize time (lead's run) | Needs |
|---|---|---|---|---|
| N0 + N1: snapshot, proof file, `verify-proof` | `feat/notarize-n0` | `6558c95`, `126a790`, `28c216b` | none | none |
| **A**: Node sidecar + proof server, app UI (N2, N3) | `feat/notarize-a-sidecar` | `96e4f25`, `984d6f8` | about 36–41 s | Node 22, proof server (Docker) |
| **B**: pure Rust wallet and in-process prover | `feat/notarize-b-rust-native` | `f0c3476` | 31 s in a debug build; about 19 s in a release build | nothing extra |
| **C**: no proof server, in-process proving in the sidecar | `feat/notarize-c-inprocess-prover` | `ec3d798` | about 162 s | Node 22 |
| **D**: the user's browser wallet (DApp Connector) | `feat/notarize-d-lace` | `373ec16` | about 34 s, with a test wallet in place of Lace | a browser wallet |
| **E**: midnight-node-toolkit as a subprocess | `feat/notarize-e-toolkit` | `0e4ea9c` | 119 s on a busy machine, 59 s on a quiet one | the toolkit and Node 22 |

How each branch was checked: a forced rebuild with a private copy of the binary, then `cargo fmt --check`, `cargo clippy --all-targets` with no warnings, and `cargo test`. Where there is TypeScript, `tsc --noEmit` and `npm test` too. Then the branch's e2e test against the devnet. Every e2e run ended with `verify-proof` saying ✔ Valid with the real block, and with tampered, never-submitted and unknown-transaction proofs rejected. No wallet seed appeared in any output or commit. All commits are signed.

**A (main line).** You can notarize from the app: the Notarize… dialog, the Notarized tile with Export proof…, a status bar item, and the Midnight page in Preferences → Accounts. The seed lives in the OS keyring. After a crash, a sent notarization is confirmed through the indexer, not sent again. The sidecar bundle is 32 MB (12 MB as tar.gz) and runs without `node_modules`. Not tested yet: see §10.

**B (pure Rust; details in §12).** The whole notarize path runs inside `metis`: build the call, pay the DUST fee, prove both proofs, submit. It is behind the cargo feature `native`, off by default, and adds about 32 MB to the binary. Crates.io only, no git dependencies. The notarize step passed with the proof server pointed at a closed port. Limits:
- Devnet only: there is no `wss://` support yet, and the DUST sync replays from the first event on every run.
- It pays from existing DUST only. It can't register NIGHT for DUST.
- The contract's program is copied by hand from the compiled contract. A mismatch is caught at proving time, and Metis refuses a contract whose verifier key differs from the one compiled in.
- Deploying the contract still uses the sidecar.

B answers §11.1 without Node or Docker once it works on Preview.

**Since then (B1, 2026-11-20, `feat/notarize-native`):** B is the app's default backend; `wss://` and an incremental DUST sync are in. See §9 "What B1 does" and §12 "Changed in B1".

**C (no proof server).** The sidecar proves with the WASM prover from a parameter cache. It is about 7 times slower than A: the DUST fee proof alone takes about 2 minutes. Peak memory is 1.6 GB. The proof server also builds from source as a 28 MB native program. That is a possible middle ground: fast proving without Docker, but a second program to ship.

**D (browser wallet).** Metis serves a page on localhost, and the user's wallet proves, pays and submits. Metis never holds a seed. Every refusal and error case passed with a seed-backed test wallet. Real Lace is untested; the manual steps are in the branch's doc.

**E (toolkit).** It works, but it stays a devnet tool:
- The toolkit takes the seed only as a command-line argument, so other programs on the machine can read it.
- It needs Node and uses 500–700 MB of disk.
- In-process proving of Compact 0.36 circuits needs the unreleased toolkit 3.0.0, which today means the Docker image pinned by digest.
- Its own PRD calls it "not a production end-user wallet".

**Still open across branches:** the Node and Docker decision (§11.1, now decided for B), the User-Agent (§11.6), CI with the Midnight crates (§11.8), real Lace for D, Preview for B to E.

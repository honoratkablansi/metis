# habit_stake: findings (H7, contract half)

`docs/HABITS.md` §9.4. Written 2026-11-21. Nothing here has run on a node
yet: the contract compiles with full keys, every circuit executes in
`@midnight-ntwrk/compact-runtime` and proves with the real prover, and the
ledger rules are taken from source and modelled in JS (§6).

## 1. Design

**Ledger**
- `stakes: Map<Bytes<32>, Stake>`. Each `Stake` holds `staker: UserAddress`,
  `referee: Bytes<32>`, `mode`, `forfeit` (address or lock),
  `forfeit_to: UserAddress`, `per_week: Uint<64>`, `start: Uint<64>`,
  `weeks: Uint<8>`, `grace: Uint<32>`.
- `outcomes: Map<Bytes<32>, Map<Uint<8>, Outcome>>`, `Outcome` = met, missed
  or expired.

**Witness:** `referee_secret()`. The referee id is
`persistentHash([pad(32, "metis:stake:referee"), secret])`.

**Circuits**
- `stake`: anyone. Checks: id non-zero and unused; referee mode only (self-
  settle is refused, TODO(H6)); referee, staker and forfeit address non-zero
  as the mode requires; `per_week > 0`; weeks 1–52; grace 1 h–14 d; `start`
  ≤ 2^40 and at most 8 weeks ahead of block time; week 0 not over. Then
  `receiveUnshielded(nativeToken(), per_week × weeks)`.
- `settle(id, k, met)`: the referee, proving the secret, between week `k`'s
  end and the end of its grace period. Pays `per_week` to the staker (met),
  to `forfeit_to` (missed, address mode), or keeps it (missed, lock mode).
- `expire(id, k)`: anyone, after the grace period. Pays the staker (an absent
  referee can't take the stake) and records the week as expired.

**Adjustments to §9.4, with reasons**
- Weeks are an index `k` from a per-stake `start` timestamp: Metis weeks are
  local dates with a configurable first day, which the contract can't know.
- "Burn" became **lock**: there is no way to burn unshielded tokens. A lock
  stake keeps missed weeks' NIGHT in the contract, and no circuit moves it.
  That holds only if the contract is deployed with an empty maintenance
  committee.
- Forfeits go only to a user address: sending to a contract needs that
  contract to accept the tokens in the same transaction.
- `settle` and `expire` windows never overlap.
- Grace is set per stake (1 h–14 d; the client default is 2 days).

**Public:** id, staker address, referee id, mode, forfeit kind and address,
amounts, schedule, grace, every week's outcome. **Private:** the referee's
secret and the habit.

## 2. Token API (verified in source)

Compact standard library, `compiler/standard-library.compact`, tag
compactc-v0.36.1:
- `nativeToken()` (line 113) is 32 zero bytes, the ledger's `NIGHT`.
- `receiveUnshielded(color, amount: Uint<128>)` records an unshielded input
  to the contract; `sendUnshielded(color, amount: Uint<128>, recipient:
  Either<ContractAddress, UserAddress>)` records an output and a claimed spend
  to the recipient (lines 292–347).
- `shieldedBurnAddress` (148) is shielded only; `UnshieldedBurn` is only an
  event type (`midnight-events.ss` 57).

midnight-ledger-v9 1.0.2 (the crate Metis links), `verify.rs`:
- balance computation 829–856, 892–904; balancing rejects negatives only
  (1431–1446); each claimed spend must be matched by a real output of that
  value and owner in the same intent and section (1732–1795); zero-value
  outputs are rejected (499); contracts can't move DUST (1985–2000);
  maintenance threshold 1929–1950.
- `semantics.rs` 1462–1500: effects recomputed when applied, contract balance
  checked. `construct.rs` 123–227 and 1056–1122: `add_calls` and the
  guaranteed/fallible split. `construct/tx_shape.rs` 69–130.

coin-structure 3.0.1 `coin.rs`: `NIGHT` 589, token types 340–375,
`PublicAddress` decoding 841–858, `UserAddress` = hash of the verifying key
925. onchain-runtime 4.0.1 `context.rs` 645–655: `Effects` field order.
onchain-state 4.0.1 `state.rs` 974–982: `ContractMaintenanceAuthority::new()`
is an empty committee, threshold 1.

compact-runtime 0.21.0 records these effects exactly, but holds no contract
balance and checks no transaction; the test harness models the ledger rules
above in JS.

## 3. Tests

Node 22.22.2, `compact` 0.5.3 with compiler 0.36.1, compact-runtime 0.21.0,
zkir-v3 3.2.1.

```sh
cd midnight/stake
./build.sh            # full keys
./build.sh --check    # reproducible byte for byte
npm install
npm test              # 20/20 pass
npm run zkcheck       # ~4 min; needs ~/.cache/midnight/zk-params/bls_midnight_2p*
```

| Circuit | ZKIR ops | Prover key | Verifier key | Proof | Prove time |
|---|---|---|---|---|---|
| stake | 115 | 0.89 MB | 1.4 KB | 3845 B | 8–15 s |
| settle | 144 | 11.3 MB | 2.1 KB | 5413 B | 70–80 s |
| expire | 125 | 0.45 MB | 1.4 KB | 3845 B | 5 s |

Covered: stake recorded with an input of `per_week × weeks`; settle met;
settle missed (address and lock); double settle rejected; non-referee
rejected; expire too early rejected; expire after grace counts as met; wrong
week and unknown stake rejected; every `stake` validation; extremes (52
weeks of 2^64−1); settle outside its window; any settle order; a 52-week run
with three stakes; the transaction model (underfunded stake rejected, surplus
lost, wrong settle output rejected). zkcheck: constraint check and a real
proof for all six call shapes; a wrong secret, a flipped `met` and a changed
payout amount are rejected.

## 4. What the Rust transaction builder must add

- **Placement:** the offer goes in the call's intent (segment 1), in the
  guaranteed offer if `add_calls` produced a guaranteed transcript, otherwise
  the fallible one; set it before `pay_fees` and `sign`.
- **`stake`:** NIGHT inputs from the wallet worth S ≥ `per_week × weeks`, and
  a change output of S − total back to the wallet. It must balance exactly: a
  surplus isn't rejected, it's lost. Before proving, refuse unless the
  contract's maintenance authority is final and its operations match the
  compiled verifier keys.
- **`settle` / `expire`:** no inputs, one output of `per_week` NIGHT to the
  recipient read from the on-chain stake. A missed week in lock mode needs no
  offer.
- The contract's balance lives in `ContractState.balance`, outside the data
  the circuits read. Fees stay DUST only. Staked NIGHT stops generating DUST
  (`semantics.rs` ~1906, inferred).
- The three circuits' Impact programs must be ported op for op from
  `managed/habit_stake/contract/index.js`, with drift tests, as
  `src/team/program.rs` does for the team contract.

## 5. Security review

Own pass plus an independent `security-reviewer`: no Critical, High or
Medium issue in the contract.

| Item | Severity | Status |
|---|---|---|
| Deployed with a non-final maintenance authority, `settle` could be replaced and every stake drained | High (deployment) | Builder refuses to stake unless the authority is final |
| Huge `start` breaks deadline casts and locks the stake | Medium | Fixed: `start ≤ 2^40` |
| Zero `per_week` makes payouts unbuildable | Medium | Fixed: `per_week > 0` |
| Undecodable `Either` argument blocks a payout | Medium | Fixed: no `Either` parameters |
| Overfunded stake without change loses NIGHT | Medium (builder) | Builder must add change |
| Stake-id squatting (fee-only DoS) | Low | Accepted; optional fix: key = hash(id, terms), ~11 MB more prover key |
| Settle/expire race at the grace end | Low | Windows disjoint; client warns near the deadline |
| Guessable referee secret | Low | Must be 32 random bytes |
| One referee id links stakes; `start` reveals the UTC offset | Low (privacy) | Per-stake referee secret; round `start` to the UTC day |
| Staker as own referee; referee as forfeit destination | Info | UI concerns |

## 6. Not verified

- No devnet or Preview run: no node has applied a `stake` or `settle`.
- Whether Preview runs exactly the ledger-v9 1.0.2 rules.
- That a NIGHT surplus is lost (inferred from the balancing rule).
- That staked NIGHT stops generating DUST and refunds restart it (read, not run).
- Proofs were generated but not verified (zkir-v3 has no verify function).
- Whether `add_calls` puts these calls in the guaranteed or fallible section
  on Preview's parameters.

## 7. Rust integration and devnet run

Written 2026-11-21. The Rust half of H7: calls built in-process like the
team's, NIGHT carried in unshielded offers, and a devnet run of every
circuit.

### 7.1 What was added

| File | What |
|---|---|
| `src/stake/contract.rs` | `Variant` (the two builds), `Circuit`, `referee_id`, `Stake`, `StakeLedger` (ledger decoding), constants |
| `src/stake/program.rs` | Impact programs for `stake`, `settle`, `expire` ported op for op from `index.js` (with `_receiveUnshielded_0` / `_sendUnshielded_0`), deploy, pre-stake check, offers |
| `src/stake/program/tests.rs` | drift tests against `stake_steps.json` and the compiled `.bzkir` |
| `src/stake/keys.rs` | prover keys from disk, checked against `provers.sha256` |
| `src/stake/cli.rs` | `metis stake …` |
| `src/native/stake.rs` | wallet side: sync, fees, NIGHT inputs, signing, proving, submitting |
| `src/native/tx.rs` | `with_call_offer`, `offer_sections` (generic, new) |
| `src/native/prover.rs` | resolves the `habit_stake/<circuit>` and `habit_stake_dev/<circuit>` keys |
| `src/cli.rs`, `src/main.rs`, `src/native/mod.rs` | dispatch, help text, `mod` lines; `flag_value`, `read_dev_config_on`, `parse_night` made `pub(crate)` |
| `test/fixtures.mjs` | `npm run fixtures`: writes `src/stake/fixtures/stake_steps.json` (9 calls) |
| `build.sh --dev` | the devnet build in `managed/habit_stake_dev/` (see 7.4) |

Notary and team behaviour is unchanged: `CallSpec` and `contract_call` are
untouched. The offer is added afterwards by the new `tx::with_call_offer`.

### 7.2 API for the app

Pure (no network), `crate::stake::program`:
- `stake_call(v: Variant, st: &StakeLedger, action: &Action, block_time: u64) -> Result<StakeCall>`.
  `Action` is `Stake(StakeTerms) | Settle { id, k, met, referee_secret } | Expire { id, k }`.
  It runs every `assert` first and fails with the contract's own message
  (with "(in N s)" for a window that hasn't opened yet). `StakeCall.night: NightFlow { into, payouts }`
  is the NIGHT the call moves.
- `check_contract(v, &ContractState) -> Result<StakeLedger>`: the pre-stake check. It refuses unless
  the maintenance authority is final (no committee, threshold ≥ 1), the entry points are exactly
  `stake`, `settle`, `expire`, and each verifier key is build `v`'s compiled-in key.
  `call_tx` runs it before building anything.
- `stake_contract(v)`, `deploy_tx(rng, network_id, v, ttl)`, `night_balance(&ContractState) -> u128`,
  `offer_parts(&NightFlow, Option<Funding>) -> Result<OfferParts>`,
  `call_tx(rng, network_id, params, address, state, call, funding: Option<Funding>, ttl) -> Result<Stx>`.
- `crate::stake::contract`: `referee_id(&secret)`, `StakeLedger::{from_data, stake, outcome, held}`,
  `Stake::{total, week_end(v, k), grace_end(v, k), payee(met)}`, `Variant::check_network`.

Wallet side, `crate::native::stake` (the `*_synced` variants take a `&Snapshot` and `Hooks`, like
`team_call_synced`; the others take a dev `Config` and a progress callback):
- `deploy_synced(s, endpoints, v, hooks) -> Result<StakeDeployed { address, landed }>`
- `create_synced(s, endpoints, v, address, &StakeRequest, hooks) -> Result<([u8; 32], StakeLanded)>`.
  `StakeRequest { per_week, weeks, referee, forfeit: ForfeitTo::{Address(String), Lock}, grace: Option<u32>, start: Option<u64> }`.
  The staker is the paying wallet and the id is random. `start: None` means the chain's current time.
  The app should pass the start of the local week, rounded to the UTC day (§5).
- `call_synced(s, endpoints, v, address, build: &dyn Fn(u64, &StakeLedger) -> Result<Action>, hooks) -> Result<StakeLanded>`.
  `StakeLanded { action, night, spent, change, guaranteed_offer, landed }`.
- `view(endpoints, v, address) -> Result<StakeContractView { address, variant, ledger, night_balance }>` (read-only, checked)
- `load_contract`, `terms`, `new_stake_id`. Dev-config wrappers: `deploy`, `create`, `call`.

How NIGHT moves, as built (FINDINGS §4):
- `stake`: `night::select` picks the wallet's NIGHT outputs, largest first, worth at least the total.
  The offer spends them, with one change output of exactly `spent − total` back to the wallet (none
  if exact). `offer_parts` refuses underfunding and zero-value outputs. The transaction is signed
  with `tx::sign` on every fee candidate, so one signature per input covers the final intent.
- `settle` / `expire`: one output of `per_week` to the recipient decoded from the on-chain `Stake`
  (`Stake::payee`). There's no offer for a missed week in lock mode. Unsigned (no inputs).
- Placement: `with_call_offer` puts the offer in the section whose transcript has the unshielded
  effects. On the devnet, `add_calls` put `stake` in the **fallible** section and `settle` /
  `expire` in the **guaranteed** one, so the stake's offer went in the fallible offer and the
  payouts in the guaranteed one. All of them landed.

Prover keys: read from `midnight/stake/managed/<build>/keys/` (the compile-time source tree), or
`$METIS_STAKE_KEYS_DIR/<build>/`. Each is checked against the pinned `provers.sha256` before use.
That's for developer builds only. TODO(H7 release): fetch on first use and pin, as `team_keys` does.

### 7.3 CLI

```
metis stake --new-referee
metis stake --native --dev-config <file> --deploy [--dev-week]
metis stake --native --dev-config <file> --create --habit-name <n> --per-week <tNIGHT> --weeks <n>
            --referee-id <hex> (--forfeit-to <addr> | --lock) [--grace <s>] [--start <unix>] [--contract <hex>] [--dev-week]
metis stake --native --dev-config <file> --settle <id> --week <k> (--met | --missed) [--referee-secret <hex>] …
metis stake --native --dev-config <file> --expire <id> --week <k> …
metis stake --native --dev-config <file> --show [<id>] …
```

`--contract` defaults to `stakeContractAddress` in the dev config, and the referee secret to
`refereeSecret`. A dev config for Preview or Preprod is refused without `--on-public-network`.
`--dev-week` is refused on any network but `undeployed`, with or without that flag. The habit's
name never goes on-chain. It's kept in `<data dir>/midnight/<network>/stakes.json` so `--show`
can label the stake.

### 7.4 The devnet build

`./build.sh --dev` writes `habit_stake_dev.compact` (git-ignored). It's the same file with two
constants changed: `WEEK_SECS` 604800 → 180 and `MIN_GRACE_SECS` 3600 → 240. The script refuses to
go on if either substitution fails or the line count changes. It compiles into
`managed/habit_stake_dev/` in 6 s. `./build.sh --dev --check` and `./build.sh --check` both
reproduce byte for byte. The generated JS differs from production only in those two constants and
the circuit hashes. The production contract and `managed/habit_stake/` are unchanged.

Both builds are compiled into Metis (verifier keys and ZKIR, about 15 KB for the devnet build) as
`Variant::DevnetShortWeek`. It's only reachable through `--dev-week` and only on `undeployed`.
Its prover keys are git-ignored like the production ones. **To commit:**
`managed/habit_stake_dev/` minus `*.prover`, since the Rust build `include_bytes!`es its verifier
keys, ZKIR and `provers.sha256`.

### 7.5 Tests

- `cargo test`: 268 passed, 0 failed, 10 ignored. 15 of them are new: `stake::program` 9,
  `stake::keys` 3, `stake::cli` 3.
- The drift test checks each of the 9 JavaScript calls: the same resulting ledger byte for byte,
  the same NIGHT effects, a preimage the compiled circuit accepts that equals the JS preimage field
  for field, and NIGHT balancing to 0 per section.
- More tests cover:
  - exact change with two inputs, and one signature per input;
  - underfunded, unfunded and over-funded payouts refused;
  - every builder refusal;
  - a wrong witness, a changed payout amount, and a production program checked against the devnet
    circuit, all rejected by the circuit;
  - the devnet build's 180 s and 240 s boundaries, checked against its circuits;
  - `check_contract` refusing a maintenance committee, threshold 0, the other build's keys, an
    extra entry point and a missing one.
- `cargo clippy --all-targets`: no warnings in the files touched. The remaining warnings are in
  `src/team/`, unchanged. `cargo check --no-default-features` builds.
- `npm test` in `midnight/stake`: 20/20.

### 7.6 Devnet run

Local devnet (node `ws://127.0.0.1:19944`, indexer 18088, network `undeployed`). Debug build.
Wallet D stakes and settles; E is the forfeit address and the second referee in the race. Throwaway
`METIS_DATA_DIR` and 0600 configs in a private temp dir. In-process proving.

Short-week contract `8adcbce3e79992f207121b40841885dee3f8dfd9cf748fe92839e738b5b2557c`. Stake
`240e6674…0844`: 5 tNIGHT × 3 weeks, grace 240 s, forfeit to E.

| Step | Transaction | Block | Fee paid / indexer (SPECK) | Prove | Inclusion | Total | Offer |
|---|---|---|---|---|---|---|---|
| deploy (final authority) | `6cc4618b5f518af59bb9e217b01aa88f0db26eae15dfbb578198edd087c72603` | 20842 | 3,472,215,182,386,356 / 3,034,396,760,394,878 | 12.1 s | 19.1 s | 32.0 s | – |
| stake 15 tNIGHT | `1acb3a03bc0b153d83784e5ecc625aedcfe927d930bf2c44d88ef621e706cd14` | 20849 | 776,546,881,293,489 / 678,630,562,081,771 | 10.6 s | 18.1 s | 30.0 s | fallible |
| settle week 0 met | `acef227c3acf3523e04eb8f71ca89e1eac2516309c1b9ebbc4e3ebb4800cc7aa` | 20881 | 481,467,429,676,000 / 420,758,257,223,109 | 19.4 s | 17.9 s | 38.4 s | guaranteed |
| settle week 1 missed → E | `20266a50c708ff03223ef7846a14a65c5a7868d168dafcc4d98a2852d6819f76` | 20914 | 566,268,931,565,902 / 494,866,971,428,572 | 25.2 s¹ | 16.8 s | 42.8 s | guaranteed |
| expire week 2 (after grace) | `48360f56b86820f7d4cde6a83cf663d4699b84839a4857940de571dd3627fee1` | 20980 | 480,627,753,133,782 / 420,024,457,142,858 | 7.4 s | 15.8 s | 23.8 s | guaranteed |

¹ proven at the same time as the racing settle below.

Sizes: 8,375 bytes (deploy), 8,214 (stake), 9,933 (settle), 8,337 (expire).

NIGHT (STAR), read back with `--wallet` and `--show` after each step:

| After | D | E | Contract |
|---|---|---|---|
| start | 10,000,000,000 (1 output) | 10,000,000,000 | – |
| stake | 9,985,000,000 | 10,000,000,000 | 15,000,000 |
| settle w0 met | 9,990,000,000 | 10,000,000,000 | 10,000,000 |
| settle w1 missed | 9,990,000,000 | 10,005,000,000 | 5,000,000 |
| expire w2 | 9,995,000,000 | 10,005,000,000 | 0 |

- The stake took D's single 10,000 tNIGHT output. The change came back as 9,985 tNIGHT exactly:
  D went down by the stake and nothing else. Fees are DUST only.
- Each payout moved exactly 5,000,000 STAR.
- At the end, the totals add up: D −15 +5 +5, E +5, contract 0. The outcomes read back as met,
  missed, expired. The change output was registered for DUST ("0 not registered").

Rejections:
- Settle 138 s early: refused by the builder ("week not over (in 138 s)").
- A settle started 8 s after week 0's end by the wall clock: refused ("week not over (in 6 s)").
  The tip's timestamp trails real time by about 15 s, and the builder uses the tip's time.
- Expire 378 s early: refused ("grace period not over").
- Settle after the grace end: refused ("grace period over").
- Double settle of week 0 after it landed: refused by the builder ("week already settled").
- **Double settle on-chain:** D (missed) and E (met, also given the referee secret) settled week 1
  at the same moment, both built on the same state. D's landed. E's
  (`5cf7598a27af437d18960faca8d696842006ec70a3f9d48ae06ef9f442ba59ae`) was taken by the node but
  never put in a block, and after 3 minutes the indexer didn't know it. E paid no fee on-chain.
  E's local wallet keeps the DUST it would have spent booked until the TTL, so E's DUST showed
  ~7×10¹² SPECK for a while.

Production build on the same devnet:
- Deploy: contract `16b23a3b93efbcfd24073acce704b28a03ad51493d0ec5a9ccf274727667dccd`, transaction
  `bd683ffba2adaceb74b177b6f867b48dea897ffd0762bc97e9eaeff0053052bd`, block 20986, 21.0 s.
- Lock stake of 1.5 × 2 tNIGHT: transaction
  `02a31ae4acb0abebb02a5ed7e84bd9f029003774eaf97af686495d4df5c0940c`, block 20990, 23.9 s, fee
  738,268,984,082,477 (indexer 645,179,200,000,001), fallible offer. D went 9,995 → 9,992 tNIGHT;
  the contract holds 3,000,000 STAR.
- Those 3 tNIGHT (devnet funds) stay there until weeks end on 2026-11-28 and 2026-12-05. They can
  be expired after 2026-11-30 and 2026-12-07 14:45 UTC.

### 7.7 Not verified

- **No settle or expire with the production build on a node** (real weeks). Its programs are
  checked against its circuits and the JS. On the node, only its deploy and stake ran.
- **Lock mode on a node:** only a lock stake ran. "A missed lock week pays nothing and the NIGHT
  stays" is covered by the drift tests and the JS model, not by a node.
- **A NIGHT surplus is lost:** still inferred. The builder never makes one, and no surplus was sent.
- **Staked NIGHT stops generating DUST:** not measured.
- **Why E's racing settle was dropped:** not established. Likely the node's pre-dispatch check, or
  the block builder, refused the stale transcript. It's not known whether a race could ever land
  as a failed transaction that pays its fee.
- **Section choice on Preview / Preprod:** whether `add_calls` makes the same choice there
  (fallible for `stake`, guaranteed for payouts) is unknown. `with_call_offer` follows the
  transcript either way.
- **Proving times are for a debug build** on a shared machine. Settle took 19–25 s, much less
  than the 70–80 s of the JS prover in §3.
- **Prover keys aren't distributed:** they're read from the source tree, with no download path yet.
- **No Preview or Preprod run** (not allowed for this task).
- **No app UI;** the API above is what it would call.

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

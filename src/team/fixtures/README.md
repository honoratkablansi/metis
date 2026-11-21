# Team contract fixtures

`team_steps.json`: one long scenario run through the compiled team contract
(`midnight/team/team.compact`, `managed/team`, Compact 0.36.1) in memory, with
`@midnight-ntwrk/compact-runtime` 0.21.0 and the reference harness
(`midnight/team/test/harness.mjs`). Read by `src/team/contract.rs` and
`src/team/program/tests.rs` with `include_str!`.

- `constructor`: the deploy's arguments (A is the first lead;
  `anon_daily_limit` 2).
- `states`: hex of the serialized `ContractState` (as an indexer returns
  it) after the deploy (`states[0]`) and after each call. Its operations
  carry no verifier keys (`initialState` doesn't set them).
- `steps`: each call: `circuit`, `args` (bytes as hex, `Uint<64>` as decimal
  strings), `witness` (the secret each witness returned), the block time
  `time`, the `before`/`after` indices into `states`, and `preimage`, the hex
  of `proofDataIntoSerializedPreimage(input, output, publicTranscript,
  privateTranscriptOutputs, circuit)` from the call's proof data.
  `anchor_anon` steps' `witness` also has `anonPath`, the Merkle path the
  anon_path witness returned (`leaf`, then per level `sibling.field` as a
  decimal string and `goes_left`).

The scenario: check-in; add_lead with 1 and 2 leads; set_policy approved by
3 leads; prune (proposed twice); add, rotate and remove members;
anchor_batch by the new payer; rotate_lead; remove_lead; add_lead into an
emptied slot; remove_inactive (start, a running notice, a check-in by
another lead, finish); add_lead up to 7 leads (the last with 6 existing);
then anonymous mode: three anonymous members added by different leads,
anchor_anon posts (k = 0 and 1, one with a path from before a later
addition), remove_anon_member, a post the next day, an anon limit change
adopted as a prune proposal by all 7 leads and applied with set_anon_limit,
and a post with the new limit. `AnonMember` n has the secret `0xc0 + n`
repeated 32 times.
People are the harness's `Person`s: generation n of person `tag` has the
secret `(tag * 16 + n) & 0xff` repeated 32 times.

How it was made (2026-11-21), from `midnight/team` with its `node_modules`
installed (`npm ci`):

```sh
node test/fixtures.mjs        # or: npm run fixtures
```

The output is deterministic: running it again gives the same file.

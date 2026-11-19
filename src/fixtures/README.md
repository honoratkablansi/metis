# Contract state fixtures

Hex-encoded contract states, as the indexer returns them in `ContractAction.state`.
`src/indexer.rs` tests read them with `include_str!`.

- `state_known.hex`: the notary contract (docs/NOTARIZE.md §3) after
  `notarize(0x11 × 32)` and `notarize(0x22 × 32)`. `count` is 2.
- `state_edge.hex`: the same, plus `notarize(0x44 × 31 ‖ 0x00)`. Keys are stored
  with trailing zero bytes stripped, so this checks the decoder, not a byte search.
- `state_live.hex`: a real `ContractCall` state from Preview (contract
  `1616a3cf33ffc2c4678323150374b89a18807335bcbabd31621c56e0d3c0d203`,
  transaction `16e2d4d03a163432566147bde6d7ea7252b36ab04d28b2d9e4f7a9251d36a33d`,
  block 179926). Another contract, with an empty ledger: it decodes but has no set.

How the first two were made (2026-11-19): the §3 contract compiled with
`compact compile` 0.36.1, then run in memory with
`@midnight-ntwrk/compact-runtime` 0.21.0 under Node:

```js
const contract = new Contract({});
const init = await contract.initialState(rt.createConstructorContext({}, '00'.repeat(32)));
let ctx = rt.createCircuitContext({ circuitId: 'notarize', contractAddress: rt.sampleContractAddress(),
  coinPublicKeyOrZswapState: '00'.repeat(32), contractState: init.currentContractState, privateState: {} });
for (const c of commitments) ctx = (await contract.circuits.notarize(ctx, c)).context;
const cs = init.currentContractState;
cs.data = new rt.ChargedState(ctx.callContext.currentQueryContext.state.state);
writeFileSync('state_known.hex', Buffer.from(cs.serialize()).toString('hex'));
```

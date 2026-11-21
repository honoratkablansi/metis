// Fixtures for the Rust side of the stake contract (src/stake/fixtures/,
// `npm run fixtures`). Runs a deterministic scenario through the compiled
// contract with the reference harness and writes, for every call: the
// circuit, its arguments and witness secret, the block time, the ledger
// before and after (serialized `ContractState`, as an indexer returns it),
// the call's NIGHT effects and its proof preimage as
// `proofDataIntoSerializedPreimage` builds it. Rust checks its own programs
// against all of it (src/stake/program.rs tests).
//
//   node test/fixtures.mjs [out.json]   (default ../../src/stake/fixtures/stake_steps.json)
import { writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import * as rt from '@midnight-ntwrk/compact-runtime';
import * as ocrt from '@midnightntwrk/onchain-runtime-v4';
import {
  StakeContract,
  stakeParams,
  pureCircuits,
  Forfeit,
  REFEREE,
  bytes,
  hex,
  userAddr,
  HOUR,
  DAY,
  WEEK,
  ZERO,
} from './harness.mjs';

const out =
  process.argv[2] ??
  fileURLToPath(new URL('../../../src/stake/fixtures/stake_steps.json', import.meta.url));

const T0 = 1_800_000_000n;
const c = await StakeContract.deploy({ time: T0 });
const cs = (await c.contract.initialState(rt.createConstructorContext({}, c.cpk))).currentContractState;

const stateHex = () => {
  cs.data = new rt.ChargedState(c.state.state);
  return Buffer.from(cs.serialize()).toString('hex');
};

const jsonArg = (v) => {
  if (v instanceof Uint8Array) return hex(v);
  if (typeof v === 'bigint') return v.toString();
  if (Array.isArray(v)) return v.map(jsonArg);
  if (v && typeof v === 'object') {
    return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, jsonArg(x)]));
  }
  return v;
};

const states = [stateHex()];
const steps = [];

async function record(name, circuit, witness, run) {
  const before = states.length - 1;
  const { res, ne } = await run();
  const pd = res.context.callProofDataTrace.at(-1);
  const preimage = ocrt.proofDataIntoSerializedPreimage(
    pd.input,
    pd.output,
    pd.publicTranscript,
    pd.privateTranscriptOutputs,
    circuit,
  );
  states.push(stateHex());
  steps.push({
    name,
    circuit,
    witness: jsonArg(witness),
    time: c.time.toString(),
    before,
    after: states.length - 1,
    effects: {
      into: ne.into.toString(),
      out: ne.out.toString(),
      claims: ne.claims.map((x) => ({ to: x.to.address, value: x.value.toString() })),
    },
    preimage: Buffer.from(preimage).toString('hex'),
  });
}

const stakeStep = (name, p) =>
  record(name, 'stake', {}, () => c.stake(p)).then(() => {
    const s = steps.at(-1);
    s.args = jsonArg({ ...p, weeks: BigInt(p.weeks) });
  });
const settleStep = (name, id, k, met, secret = REFEREE) =>
  record(name, 'settle', { referee: secret }, () => c.settle(secret, id, k, met)).then(() => {
    steps.at(-1).args = jsonArg({ id, k: BigInt(k), met });
  });
const expireStep = (name, id, k) =>
  record(name, 'expire', {}, () => c.expire(id, k)).then(() => {
    steps.at(-1).args = jsonArg({ id, k: BigInt(k) });
  });

// An address-mode stake of 3 weeks starting now.
const a = stakeParams(T0, { id: bytes(0x11), weeks: 3, perWeek: 2_500_000n });
c.time = T0 + 5n;
await stakeStep('stake A (address, 3 weeks)', a);
// A lock-mode stake starting 4 weeks ahead (start - MAX_LEAD in the past).
const b = stakeParams(T0, {
  id: bytes(0x22),
  forfeit: Forfeit.lock,
  forfeitTo: { bytes: ZERO },
  weeks: 2,
  perWeek: 7n,
  start: T0 + 4n * WEEK,
  grace: HOUR,
  referee: pureCircuits.referee_id(bytes(0xcc)),
});
await stakeStep('stake B (lock, starts in 4 weeks)', b);

c.time = StakeContract.weekEnd(a, 0) + 10n;
await settleStep('settle A week 0 met', a.id, 0, true);
c.time = StakeContract.weekEnd(a, 1);
await settleStep('settle A week 1 missed (to the forfeit address)', a.id, 1, false);
c.time = StakeContract.graceEnd(a, 2);
await expireStep('expire A week 2', a.id, 2);

c.time = StakeContract.weekEnd(b, 1) + 1n;
await settleStep('settle B week 1 missed (lock: no payout)', b.id, 1, false, bytes(0xcc));
c.time = StakeContract.graceEnd(b, 0) + DAY;
await expireStep('expire B week 0', b.id, 0);

// A third stake, 52 weeks of the largest amount, settled met in week 51.
const m = stakeParams(c.time, {
  id: bytes(0x33),
  staker: userAddr(0xa2),
  forfeitTo: userAddr(0xc2),
  weeks: 52,
  perWeek: (1n << 64n) - 1n,
  grace: 14n * DAY,
});
await stakeStep('stake M (52 weeks of 2^64-1)', m);
c.time = StakeContract.weekEnd(m, 51) + 14n * DAY - 1n;
await settleStep('settle M week 51 met, last second', m.id, 51, true);

writeFileSync(out, JSON.stringify({ T0: T0.toString(), states, steps }, null, 1) + '\n');
console.log(`wrote ${steps.length} steps, ${states.length} states to ${out}`);

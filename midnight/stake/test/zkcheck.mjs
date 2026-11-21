// ZK-level checks: `npm run zkcheck`. For each circuit, runs a successful
// call in compact-runtime, turns its proof data into the prover's preimage
// and
//   1. checks it against the compiled ZKIR (@midnightntwrk/zkir-v3 check),
//   2. generates a real PLONK proof with the compiled prover key and the
//      public parameters in $MIDNIGHT_PARAMS (default ~/.cache/midnight/zk-params,
//      files bls_midnight_2p<k>), as the proof server would,
// then checks that tampered preimages are rejected: a wrong referee secret,
// a flipped `met`, a different payout amount in the public transcript.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import * as rt from '@midnight-ntwrk/compact-runtime';
import * as zkir from '@midnightntwrk/zkir-v3';
import { StakeContract, stakeParams, REFEREE, Forfeit, ZERO, bytes } from './harness.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const managed = join(here, '..', 'managed', 'habit_stake');
const params = process.env.MIDNIGHT_PARAMS ?? join(homedir(), '.cache', 'midnight', 'zk-params');

const provider = {
  async lookupKey(loc) {
    return {
      proverKey: readFileSync(join(managed, 'keys', `${loc}.prover`)),
      verifierKey: readFileSync(join(managed, 'keys', `${loc}.verifier`)),
      ir: readFileSync(join(managed, 'zkir', `${loc}.bzkir`)),
    };
  },
  async getParams(k) {
    return readFileSync(join(params, `bls_midnight_2p${k}`));
  },
};

const preimage = (circuit, pd) =>
  rt.proofDataIntoSerializedPreimage(pd.input, pd.output, pd.publicTranscript, pd.privateTranscriptOutputs, circuit);

const clone = (pd) => structuredClone({
  input: pd.input,
  output: pd.output,
  publicTranscript: pd.publicTranscript,
  privateTranscriptOutputs: pd.privateTranscriptOutputs,
});

async function rejected(label, circuit, pd) {
  let ok = false;
  try {
    await zkir.check(preimage(circuit, pd), provider);
  } catch (e) {
    ok = true;
    console.log(`  rejected as expected: ${label} (${String(e?.message ?? e).split('\n')[0]})`);
  }
  assert.ok(ok, `${label} was accepted`);
}

// One run touching every circuit and every payout path.
const T0 = 1_800_000_000n;
const c = await StakeContract.deploy({ time: T0 });
const p = stakeParams(T0);
const l = stakeParams(T0, { forfeit: Forfeit.lock, forfeitTo: { bytes: ZERO } });
await c.stake(p);
await c.stake(l);
c.time = StakeContract.weekEnd(p, 0);
await c.settle(REFEREE, p.id, 0, true); // met -> staker
c.time = StakeContract.weekEnd(p, 1);
await c.settle(REFEREE, p.id, 1, false); // missed -> forfeit address
c.time = StakeContract.weekEnd(l, 1);
await c.settle(REFEREE, l.id, 1, false); // missed -> locked
c.time = StakeContract.graceEnd(p, 2);
await c.expire(p.id, 2); // expired -> staker

const labels = ['stake (address)', 'stake (lock)', 'settle met', 'settle missed', 'settle missed (lock)', 'expire'];
assert.equal(c.proofs.length, labels.length);
for (const [i, { circuit, pd }] of c.proofs.entries()) {
  const pre = preimage(circuit, pd);
  await zkir.check(pre, provider);
  const t = Date.now();
  const proof = await zkir.prove(pre, provider);
  console.log(`ok ${labels[i]}: check passed, proof ${proof.length} bytes in ${Date.now() - t} ms`);
}

// Tampering, on the "settle missed" call.
const { circuit, pd } = c.proofs[3];
{
  const t = clone(pd);
  t.privateTranscriptOutputs[0].value = [bytes(0xcc)];
  await rejected('wrong referee secret', circuit, t);
}
{
  const t = clone(pd);
  const v = t.input.value;
  v[v.length - 1] = new Uint8Array([1]); // met: false -> true
  await rejected('met flipped in the input', circuit, t);
}
{
  // Change the payout amount pushed into the effects (1_000_000 = 0x0f4240).
  const t = clone(pd);
  const s = JSON.stringify(t.publicTranscript, (_, v) => (v instanceof Uint8Array ? { u8: [...v] } : typeof v === 'bigint' ? { big: v.toString() } : v));
  const target = JSON.stringify({ u8: [0x40, 0x42, 0x0f] });
  assert.ok(s.includes(target), 'payout amount not found in the transcript');
  const tampered = JSON.parse(s.replace(target, JSON.stringify({ u8: [0x40, 0x42, 0x10] })), (_, v) =>
    v && typeof v === 'object' && 'u8' in v ? new Uint8Array(v.u8) : v && typeof v === 'object' && 'big' in v ? BigInt(v.big) : v,
  );
  t.publicTranscript = tampered;
  await rejected('payout amount changed in the public transcript', circuit, t);
}
console.log('zkcheck: all circuits proved, all tampering rejected');
